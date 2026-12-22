#![deny(unsafe_code)]

//! Check A: Served CLI and MCP surface parity against `registries/verbs.toml`
//! (`frob.verbs.parity/1`, `NJL-02`, `GATE-TETHER-02`, `INV-TETHER-01`, `INV-TETHER-02`).
//!
//! Compares served surfaces (never generator internals) against independent NJL-01
//! expectations from `super::expect`, enforcing the closed accepted-differences list
//! (`EXEMPTIONS`: `unknown-verb`; `DECLARED_DIFFERENCES`: `wait-default`, `verb-invoke`,
//! `session-focus-mcp`).
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use frob_core::registry::refusals::RefusalRegistry;

use crate::e2e::json::{JsonValue, obj};

use super::expect::{ExpectedVerbSpec, MAX_DESCRIPTION_CHARS, expect_verb};
use super::mcp_client::{McpCallOutcome, McpClient, McpToolInfo};
use super::{
    BASE_MCP_TOOLS, COMPAT_TOOL_NAME, DiffClass, IdentityRow, RegistryDoc, VerbKind, VerbRow,
    build_inverse_name_map_refs, classify_accepted_diff, load_identities, parse_json_strict,
    parse_milestone_num, resolve_mcp_tool, substitute_example_identities, to_canonical_json,
    verb_to_cli_path, verb_to_mcp_tool,
};

/// Schema identifier of the parity record.
pub const PARITY_RECORD_SCHEMA: &str = "frob.verbs.parity/1";

/// One per-verb field mismatch between registry expectation, CLI, and MCP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDiff {
    pub verb: String,
    pub field: String,
    pub registry: String,
    pub cli: String,
    pub mcp: String,
}

/// One behavioural spot-check failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BehaviourDiff {
    pub verb: String,
    pub check: String,
    pub detail: String,
}

/// One explicitly skipped spot check (logged apart from passes, e.g., `N32a-09` at M0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedCheck {
    pub verb: String,
    pub check: String,
    pub reason: String,
}

/// Complete `frob.verbs.parity/1` output record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParityRecord {
    pub schema: String,
    pub cluster: String,
    pub milestone: String,
    pub registry: usize,
    pub cli: usize,
    pub mcp: usize,
    pub registry_digest: String,
    pub transports: Vec<String>,
    pub configuration: String,
    pub missing_cli: Vec<String>,
    pub missing_mcp: Vec<String>,
    pub extra_cli: Vec<String>,
    pub extra_mcp: Vec<String>,
    pub field_diffs: Vec<FieldDiff>,
    pub behaviour_diffs: Vec<BehaviourDiff>,
    pub skipped_checks: Vec<SkippedCheck>,
    pub exemptions_used: Vec<String>,
    pub declared_differences_used: Vec<String>,
}

impl ParityRecord {
    /// True iff every difference list is empty (gate condition).
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.missing_cli.is_empty()
            && self.missing_mcp.is_empty()
            && self.extra_cli.is_empty()
            && self.extra_mcp.is_empty()
            && self.field_diffs.is_empty()
            && self.behaviour_diffs.is_empty()
    }

    /// Render as `JsonValue` matching `frob.verbs.parity/1`.
    #[must_use]
    pub fn to_json_value(&self) -> JsonValue {
        let str_arr = |items: &[String]| {
            JsonValue::Array(items.iter().cloned().map(JsonValue::String).collect())
        };
        obj(vec![
            ("schema", JsonValue::String(self.schema.clone())),
            ("cluster", JsonValue::String(self.cluster.clone())),
            ("milestone", JsonValue::String(self.milestone.clone())),
            ("registry", JsonValue::Number(self.registry.to_string())),
            ("cli", JsonValue::Number(self.cli.to_string())),
            ("mcp", JsonValue::Number(self.mcp.to_string())),
            (
                "registry_digest",
                JsonValue::String(self.registry_digest.clone()),
            ),
            ("transports", str_arr(&self.transports)),
            (
                "configuration",
                JsonValue::String(self.configuration.clone()),
            ),
            ("missing_cli", str_arr(&self.missing_cli)),
            ("missing_mcp", str_arr(&self.missing_mcp)),
            ("extra_cli", str_arr(&self.extra_cli)),
            ("extra_mcp", str_arr(&self.extra_mcp)),
            (
                "field_diffs",
                JsonValue::Array(
                    self.field_diffs
                        .iter()
                        .map(|d| {
                            obj(vec![
                                ("verb", JsonValue::String(d.verb.clone())),
                                ("field", JsonValue::String(d.field.clone())),
                                ("registry", JsonValue::String(d.registry.clone())),
                                ("cli", JsonValue::String(d.cli.clone())),
                                ("mcp", JsonValue::String(d.mcp.clone())),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "behaviour_diffs",
                JsonValue::Array(
                    self.behaviour_diffs
                        .iter()
                        .map(|d| {
                            obj(vec![
                                ("verb", JsonValue::String(d.verb.clone())),
                                ("check", JsonValue::String(d.check.clone())),
                                ("detail", JsonValue::String(d.detail.clone())),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "skipped_checks",
                JsonValue::Array(
                    self.skipped_checks
                        .iter()
                        .map(|s| {
                            obj(vec![
                                ("verb", JsonValue::String(s.verb.clone())),
                                ("check", JsonValue::String(s.check.clone())),
                                ("reason", JsonValue::String(s.reason.clone())),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("exemptions_used", str_arr(&self.exemptions_used)),
            (
                "declared_differences_used",
                str_arr(&self.declared_differences_used),
            ),
        ])
    }

    /// Serialize to canonical D0 JSON string.
    pub fn to_canonical_json(&self) -> Result<String, String> {
        to_canonical_json(&self.to_json_value()).map_err(|e| e.to_string())
    }
}

/// Captured CLI metadata for one verb (from `frob <cli path> --help --json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliVerbHelp {
    pub verb: String,
    pub entry_name: String,
    pub input_schema: JsonValue,
    pub output_schema: JsonValue,
    pub refusals: Vec<u16>,
    pub examples: Vec<String>,
}

/// Captured CLI surface snapshot for parity comparison.
#[derive(Debug, Clone, Default)]
pub struct CliSurfaceSnapshot {
    /// Verbs reported by `frob robot-docs --json`.
    pub listed_verbs: BTreeSet<String>,
    /// Per-verb help records (`frob <cli path> --help --json`).
    pub help_by_verb: BTreeMap<String, CliVerbHelp>,
    /// Map `verb -> linked` from `frob capabilities --json`.
    pub linked_by_verb: BTreeMap<String, bool>,
    /// Exit code and refusal code returned by an unknown CLI verb probe.
    pub unknown_verb_probe: Option<(i32, Option<String>)>,
}

/// Captured MCP surface snapshot for parity comparison.
#[derive(Debug, Clone, Default)]
pub struct McpSurfaceSnapshot {
    /// Transport names observed (e.g. `["stdio"]`, `["http"]`, `["stdio", "http"]`).
    pub transports: Vec<String>,
    /// All tools returned by `tools/list`.
    pub tools: Vec<McpToolInfo>,
    /// Unknown-tool JSON-RPC probe outcome.
    pub unknown_tool_probe: Option<McpCallOutcome>,
}

/// Captured per-verb behavioural probe observations on CLI and/or MCP.
#[derive(Debug, Clone, Default)]
pub struct BehaviouralProbe {
    pub verb: String,
    /// `(exit_code, refusal_code)` on CLI misspelt-parameter call.
    pub cli_misspelt: Option<(i32, Option<String>)>,
    /// MCP misspelt-parameter outcome (`is_error`, refusal code).
    pub mcp_misspelt: Option<(bool, Option<String>)>,
    /// `(exit_code, refusal_code)` on CLI call without `--key` (for `run`/`mutate`).
    pub cli_missing_key: Option<(i32, Option<String>)>,
    /// `(exit_code, refusal_code)` on CLI call to check handler presence (`724` vs answers).
    pub cli_handler_probe: Option<(i32, Option<String>)>,
}

/// Enforce `INV-TETHER-02`: stdout of a `--json` invocation contains zero or more
/// `frob.progress/1` lines followed by **EXACTLY ONE** `frob.envelope/1` JSON object.
pub fn parse_single_envelope_stream(stdout: &str) -> Result<JsonValue, String> {
    let mut envelopes = Vec::new();
    for (idx, raw_line) in stdout.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val = parse_json_strict(trimmed.as_bytes())
            .map_err(|e| format!("INV-TETHER-02 violation at stdout line {}: {e}", idx + 1))?;
        let schema = val.get("schema").and_then(JsonValue::as_str);
        match schema {
            Some("frob.progress/1") => {
                if !envelopes.is_empty() {
                    return Err(format!(
                        "INV-TETHER-02 violation: progress line after terminal envelope at line {}",
                        idx + 1
                    ));
                }
            }
            Some("frob.envelope/1") => {
                envelopes.push(val);
            }
            other => {
                return Err(format!(
                    "INV-TETHER-02 violation: unexpected JSON object schema {:?} at line {}",
                    other,
                    idx + 1
                ));
            }
        }
    }
    match envelopes.len() {
        0 => Err("INV-TETHER-02 violation: stdout emitted zero envelopes".to_owned()),
        1 => Ok(envelopes.remove(0)),
        n => Err(format!(
            "INV-TETHER-02 violation: stdout emitted {n} envelopes (expected exactly 1)"
        )),
    }
}

/// Tag a difference using the closed accepted-differences table, failing if unknown or
/// placed in the wrong bucket (`exemptions_used` may hold ONLY `"unknown-verb"`).
pub fn record_accepted_diff(
    tag: &str,
    exemptions_used: &mut BTreeSet<String>,
    declared_used: &mut BTreeSet<String>,
) -> Result<DiffClass, String> {
    let class = classify_accepted_diff(tag)?;
    match class {
        DiffClass::Exemption => {
            exemptions_used.insert(tag.to_owned());
        }
        DiffClass::DeclaredDifference => {
            declared_used.insert(tag.to_owned());
        }
    }
    Ok(class)
}

/// Pure, deterministic parity comparator driving both live CLI/MCP runs and unit tests.
#[allow(clippy::too_many_arguments)]
pub fn compare_surfaces(
    doc: &RegistryDoc,
    refusals: &RefusalRegistry,
    raw_input_schemas: &BTreeMap<String, String>,
    cluster: Option<&str>,
    milestone: &str,
    configuration: &str,
    cli: &CliSurfaceSnapshot,
    mcp: Option<&McpSurfaceSnapshot>,
    probes: &[BehaviouralProbe],
) -> ParityRecord {
    let rows = doc.rows_for_cluster(cluster);
    let reg_names: BTreeSet<String> = rows.iter().map(|r| r.name.clone()).collect();
    let inverse_cluster = build_inverse_name_map_refs(&rows);
    let inverse_full: BTreeMap<String, String> = doc
        .rows
        .iter()
        .map(|r| (verb_to_mcp_tool(&r.name), r.name.clone()))
        .collect();

    let mut exemptions_used = BTreeSet::new();
    let mut declared_used = BTreeSet::new();

    // 1. CLI set diffs: R \ C and C \ R (filtering C to cluster when cluster is specified).
    let cli_in_scope: BTreeSet<String> = cli
        .listed_verbs
        .iter()
        .filter(|v| {
            cluster.is_none_or(|c| {
                doc.find(v).map_or_else(
                    || v.starts_with(&format!("{c}.")) || v.as_str() == c,
                    |r| r.cluster == c,
                )
            })
        })
        .cloned()
        .collect();
    let missing_cli: Vec<String> = reg_names.difference(&cli_in_scope).cloned().collect();
    let extra_cli: Vec<String> = cli_in_scope.difference(&reg_names).cloned().collect();

    // 2. MCP set diffs: R \ M and M \ R under strict inverse name map.
    let mut missing_mcp = Vec::new();
    let mut extra_mcp = Vec::new();
    let mut mcp_by_verb: BTreeMap<String, &McpToolInfo> = BTreeMap::new();
    let mut mcp_count = 0usize;
    let mut transports = Vec::new();

    if let Some(mcp_snap) = mcp {
        transports = mcp_snap.transports.clone();
        let mut mcp_verbs_in_scope = BTreeSet::new();
        for tool in &mcp_snap.tools {
            if tool.name == COMPAT_TOOL_NAME {
                let _ =
                    record_accepted_diff("verb-invoke", &mut exemptions_used, &mut declared_used);
                continue;
            }
            if let Some(verb) = resolve_mcp_tool(&inverse_cluster, &tool.name) {
                mcp_verbs_in_scope.insert(verb.to_owned());
                mcp_by_verb.insert(verb.to_owned(), tool);
            } else if cluster.is_some()
                && BASE_MCP_TOOLS.contains(&tool.name.as_str())
                && inverse_full.contains_key(&tool.name)
            {
                // Base tools (`session_focus`, `job_wait`, `job_cancel`) are always listed
                // alongside any cluster-focused listing when registered.
                continue;
            } else if cluster.is_some()
                && let Some(other_verb) = resolve_mcp_tool(&inverse_full, &tool.name)
            {
                // Tool belongs to another registered cluster when server returned `--clusters all`.
                if doc
                    .find(other_verb)
                    .is_some_and(|r| Some(r.cluster.as_str()) != cluster)
                {
                    continue;
                }
                extra_mcp.push(tool.name.clone());
            } else {
                extra_mcp.push(tool.name.clone());
            }
        }
        mcp_count = mcp_verbs_in_scope.len();
        missing_mcp = reg_names.difference(&mcp_verbs_in_scope).cloned().collect();
        extra_mcp.sort();
        extra_mcp.dedup();
    }

    // 3. Per-verb field comparison against independent NJL-01 expectations.
    let mut field_diffs = Vec::new();
    for row in &rows {
        if row.kind == VerbKind::Run || row.actions.iter().any(|a| a.kind == VerbKind::Run) {
            let _ = record_accepted_diff("wait-default", &mut exemptions_used, &mut declared_used);
        }
        if row.name == "session.focus" {
            let _ = record_accepted_diff(
                "session-focus-mcp",
                &mut exemptions_used,
                &mut declared_used,
            );
        }

        let raw_in = raw_input_schemas
            .get(&row.name)
            .map(String::as_str)
            .unwrap_or("{}");
        let checks = doc.admission_checks_for(&row.name);
        let expected = expect_verb(row, raw_in, refusals, &checks);

        compare_verb_fields(
            row,
            &expected,
            cli.help_by_verb.get(&row.name),
            mcp_by_verb.get(&row.name).copied(),
            &mut field_diffs,
        );
    }

    // 4. Behavioural spot checks (unknown-verb exemption, 802, 805/M0-skip, 724 by handler presence).
    let mut behaviour_diffs = Vec::new();
    let mut skipped_checks = Vec::new();

    if let Some((cli_exit, ref cli_code)) = cli.unknown_verb_probe {
        let cli_ok = cli_exit == 3 && cli_code.as_deref() == Some("FROB-REF-801");
        if !cli_ok {
            behaviour_diffs.push(BehaviourDiff {
                verb: "__unknown__".into(),
                check: "unknown-verb-cli".into(),
                detail: format!(
                    "expected exit=3 FROB-REF-801, observed exit={cli_exit} code={cli_code:?}"
                ),
            });
        }
    }
    if let Some(mcp_snap) = mcp
        && let Some(ref probe) = mcp_snap.unknown_tool_probe
    {
        match probe {
            McpCallOutcome::JsonRpcError { code, message }
                if *code == -32602 && message.to_ascii_lowercase().contains("unknown tool") =>
            {
                let _ =
                    record_accepted_diff("unknown-verb", &mut exemptions_used, &mut declared_used);
            }
            other => {
                behaviour_diffs.push(BehaviourDiff {
                    verb: "__unknown__".into(),
                    check: "unknown-verb-mcp".into(),
                    detail: format!("expected JSON-RPC -32602 Unknown tool, observed {other:?}"),
                });
            }
        }
    }

    let build_m = parse_milestone_num(milestone).unwrap_or(0);
    for probe in probes {
        let Some(row) = doc.find(&probe.verb) else {
            continue;
        };
        if let Some((exit, ref code)) = probe.cli_misspelt
            && (exit != 3 || code.as_deref() != Some("FROB-REF-802"))
        {
            behaviour_diffs.push(BehaviourDiff {
                verb: probe.verb.clone(),
                check: "misspelt-param-cli".into(),
                detail: format!("expected exit=3 FROB-REF-802, got exit={exit} code={code:?}"),
            });
        }
        if let Some((is_err, ref code)) = probe.mcp_misspelt
            && (!is_err || code.as_deref() != Some("FROB-REF-802"))
        {
            behaviour_diffs.push(BehaviourDiff {
                verb: probe.verb.clone(),
                check: "misspelt-param-mcp".into(),
                detail: format!(
                    "expected MCP tool error FROB-REF-802, got is_error={is_err} code={code:?}"
                ),
            });
        }

        let needs_key_check = matches!(row.kind, VerbKind::Run | VerbKind::Mutate);
        if needs_key_check && let Some((exit, ref code)) = probe.cli_missing_key {
            if build_m == 0 {
                // In M0, admission transaction N32a-09 has not landed yet: log skip, never pass!
                skipped_checks.push(SkippedCheck {
                    verb: probe.verb.clone(),
                    check: "missing-idempotency-key".into(),
                    reason: "N32a-09".into(),
                });
            } else if row.key_optional {
                if code.as_deref() == Some("FROB-REF-805") {
                    behaviour_diffs.push(BehaviourDiff {
                        verb: probe.verb.clone(),
                        check: "key-optional".into(),
                        detail: "key_optional verb unexpectedly refused with FROB-REF-805".into(),
                    });
                }
            } else if exit != 3 || code.as_deref() != Some("FROB-REF-805") {
                behaviour_diffs.push(BehaviourDiff {
                    verb: probe.verb.clone(),
                    check: "missing-idempotency-key".into(),
                    detail: format!(
                        "expected exit=3 FROB-REF-805 without idempotency key, got exit={exit} code={code:?}"
                    ),
                });
            }
        }

        // Handler presence check: decided strictly by `capabilities` (`linked`), NEVER `first_milestone`.
        if let Some((exit, ref code)) = probe.cli_handler_probe
            && let Some(&linked) = cli.linked_by_verb.get(&probe.verb)
        {
            if !linked {
                if exit != 5 || code.as_deref() != Some("FROB-REF-724") {
                    behaviour_diffs.push(BehaviourDiff {
                        verb: probe.verb.clone(),
                        check: "absent-handler-724".into(),
                        detail: format!(
                            "unlinked verb must return exit=5 FROB-REF-724, got exit={exit} code={code:?}"
                        ),
                    });
                }
            } else if exit == 5 && code.as_deref() == Some("FROB-REF-724") {
                behaviour_diffs.push(BehaviourDiff {
                    verb: probe.verb.clone(),
                    check: "linked-handler-answered-724".into(),
                    detail:
                        "verb listed implemented by capabilities unexpectedly answered FROB-REF-724"
                            .into(),
                });
            }
        }
    }

    ParityRecord {
        schema: PARITY_RECORD_SCHEMA.to_owned(),
        cluster: cluster.unwrap_or("all").to_owned(),
        milestone: milestone.to_owned(),
        registry: reg_names.len(),
        cli: cli_in_scope.len(),
        mcp: mcp_count,
        registry_digest: doc.digest_hex.clone(),
        transports,
        configuration: configuration.to_owned(),
        missing_cli,
        missing_mcp,
        extra_cli,
        extra_mcp,
        field_diffs,
        behaviour_diffs,
        skipped_checks,
        exemptions_used: exemptions_used.into_iter().collect(),
        declared_differences_used: declared_used.into_iter().collect(),
    }
}

fn compare_verb_fields(
    row: &VerbRow,
    expected: &ExpectedVerbSpec,
    cli_help: Option<&CliVerbHelp>,
    mcp_tool: Option<&McpToolInfo>,
    diffs: &mut Vec<FieldDiff>,
) {
    let expected_codes_str = format_codes(&expected.refusals);

    // 1. Examples non-empty.
    if row.examples.is_empty() {
        diffs.push(FieldDiff {
            verb: row.name.clone(),
            field: "examples".into(),
            registry: "non-empty".into(),
            cli: "empty".into(),
            mcp: "n/a".into(),
        });
    }

    // 2. CLI help checks.
    if let Some(ch) = cli_help {
        if ch.entry_name != row.name {
            diffs.push(FieldDiff {
                verb: row.name.clone(),
                field: "entry.name".into(),
                registry: row.name.clone(),
                cli: ch.entry_name.clone(),
                mcp: mcp_tool.map_or_else(|| "n/a".into(), |m| m.name.clone()),
            });
        }
        if ch.examples.is_empty() {
            diffs.push(FieldDiff {
                verb: row.name.clone(),
                field: "examples".into(),
                registry: format!("{} example(s)", row.examples.len()),
                cli: "empty".into(),
                mcp: "n/a".into(),
            });
        }
        let mut cli_refs = ch.refusals.clone();
        cli_refs.sort_unstable();
        cli_refs.dedup();
        if cli_refs != expected.refusals {
            diffs.push(FieldDiff {
                verb: row.name.clone(),
                field: "refusals".into(),
                registry: expected_codes_str.clone(),
                cli: format_codes(&cli_refs),
                mcp: "checked-separately".into(),
            });
        }
        check_input_schema_common_props(row, expected, "cli", &ch.input_schema, diffs);

        let expected_out_id = format!("frob.envelope/1;verb={}", row.name);
        let cli_out_id = ch
            .output_schema
            .get("$id")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        if cli_out_id != expected_out_id {
            diffs.push(FieldDiff {
                verb: row.name.clone(),
                field: "output_schema.$id".into(),
                registry: expected_out_id,
                cli: cli_out_id.to_owned(),
                mcp: "checked-separately".into(),
            });
        }
    }

    // 3. MCP tool checks.
    if let Some(mt) = mcp_tool {
        let exp_tool = verb_to_mcp_tool(&row.name);
        if mt.name != exp_tool {
            diffs.push(FieldDiff {
                verb: row.name.clone(),
                field: "mcp.name".into(),
                registry: exp_tool,
                cli: row.name.clone(),
                mcp: mt.name.clone(),
            });
        }
        let desc_len = mt.description.chars().count();
        if desc_len == 0 || desc_len > MAX_DESCRIPTION_CHARS {
            diffs.push(FieldDiff {
                verb: row.name.clone(),
                field: "description".into(),
                registry: format!("1..={MAX_DESCRIPTION_CHARS} chars"),
                cli: "n/a".into(),
                mcp: format!("{desc_len} chars"),
            });
        }

        // Check MCP refusals (both structured list if present AND description refusal mentions).
        if let Some(ref explicit) = mt.explicit_refusals {
            let mut got = explicit.clone();
            got.sort_unstable();
            got.dedup();
            if got != expected.refusals {
                diffs.push(FieldDiff {
                    verb: row.name.clone(),
                    field: "refusals".into(),
                    registry: expected_codes_str.clone(),
                    cli: cli_help.map_or_else(|| "n/a".into(), |c| format_codes(&c.refusals)),
                    mcp: format_codes(&got),
                });
            }
        }
        let missing_in_desc: Vec<u16> = expected
            .refusals
            .iter()
            .copied()
            .filter(|code| !description_mentions_refusal(&mt.description, *code))
            .collect();
        if !missing_in_desc.is_empty() {
            diffs.push(FieldDiff {
                verb: row.name.clone(),
                field: "description.refusals".into(),
                registry: expected_codes_str.clone(),
                cli: cli_help.map_or_else(|| "n/a".into(), |c| format_codes(&c.refusals)),
                mcp: format!(
                    "missing codes in description: {}",
                    format_codes(&missing_in_desc)
                ),
            });
        }

        // Check MCP inputSchema common properties + `idempotency_key` never in `required`.
        check_input_schema_common_props(row, expected, "mcp", &mt.input_schema, diffs);

        // Check MCP inputSchema agrees with CLI input_schema when both are present.
        if let Some(ch) = cli_help
            && let (Ok(cli_c), Ok(mcp_c)) = (
                to_canonical_json(&ch.input_schema),
                to_canonical_json(&mt.input_schema),
            )
            && cli_c != mcp_c
        {
            diffs.push(FieldDiff {
                verb: row.name.clone(),
                field: "input_schema".into(),
                registry: row.input_schema.clone(),
                cli: format!("canonical len {}", cli_c.len()),
                mcp: format!("canonical len {} (differs from CLI)", mcp_c.len()),
            });
        }

        // Check MCP outputSchema matches specialized `frob.envelope/1`.
        if let Some(ref out_schema) = mt.output_schema {
            let expected_out_id = format!("frob.envelope/1;verb={}", row.name);
            let mcp_out_id = out_schema
                .get("$id")
                .and_then(JsonValue::as_str)
                .unwrap_or("");
            if mcp_out_id != expected_out_id {
                diffs.push(FieldDiff {
                    verb: row.name.clone(),
                    field: "output_schema.$id".into(),
                    registry: expected_out_id,
                    cli: "checked-separately".into(),
                    mcp: mcp_out_id.to_owned(),
                });
            }
        } else {
            diffs.push(FieldDiff {
                verb: row.name.clone(),
                field: "output_schema".into(),
                registry: format!("frob.envelope/1;verb={}", row.name),
                cli: "present".into(),
                mcp: "missing".into(),
            });
        }

        // Check MCP tags.
        if mt.tags != expected.tags {
            diffs.push(FieldDiff {
                verb: row.name.clone(),
                field: "tags".into(),
                registry: expected.tags.join(","),
                cli: "n/a".into(),
                mcp: mt.tags.join(","),
            });
        }

        // Check MCP annotations.
        match mt.annotations {
            Some(got) if got == expected.annotations => {}
            Some(got) => {
                diffs.push(FieldDiff {
                    verb: row.name.clone(),
                    field: "annotations".into(),
                    registry: format_annotations(expected.annotations),
                    cli: "n/a".into(),
                    mcp: format_annotations(got),
                });
            }
            None => {
                diffs.push(FieldDiff {
                    verb: row.name.clone(),
                    field: "annotations".into(),
                    registry: format_annotations(expected.annotations),
                    cli: "n/a".into(),
                    mcp: "missing".into(),
                });
            }
        }
    }
}

fn check_input_schema_common_props(
    row: &VerbRow,
    expected: &ExpectedVerbSpec,
    surface: &str,
    schema: &JsonValue,
    diffs: &mut Vec<FieldDiff>,
) {
    let props = schema.get("properties");
    for cp in &expected.common_properties {
        let present = props.and_then(|p| p.get(cp.name));
        if present.is_none() {
            diffs.push(FieldDiff {
                verb: row.name.clone(),
                field: format!("{surface}.input_schema.properties.{}", cp.name),
                registry: "present".into(),
                cli: if surface == "cli" {
                    "missing".into()
                } else {
                    "n/a".into()
                },
                mcp: if surface == "mcp" {
                    "missing".into()
                } else {
                    "n/a".into()
                },
            });
        } else if let (Some(prop_val), Some(expected_rule)) = (present, cp.key_rule) {
            let got_rule = prop_val
                .get("x-frob-key")
                .and_then(JsonValue::as_str)
                .unwrap_or("missing");
            if got_rule != expected_rule.as_str() {
                diffs.push(FieldDiff {
                    verb: row.name.clone(),
                    field: format!("{surface}.input_schema.properties.idempotency_key.x-frob-key"),
                    registry: expected_rule.as_str().into(),
                    cli: if surface == "cli" {
                        got_rule.into()
                    } else {
                        "n/a".into()
                    },
                    mcp: if surface == "mcp" {
                        got_rule.into()
                    } else {
                        "n/a".into()
                    },
                });
            }
        }
    }

    // Rule: `idempotency_key` must NEVER appear in `input_schema.required`.
    if let Some(req) = schema.get("required").and_then(JsonValue::as_array)
        && req.iter().any(|v| v.as_str() == Some("idempotency_key"))
    {
        diffs.push(FieldDiff {
            verb: row.name.clone(),
            field: format!("{surface}.input_schema.required"),
            registry: "idempotency_key forbidden in required".into(),
            cli: if surface == "cli" {
                "contains idempotency_key".into()
            } else {
                "n/a".into()
            },
            mcp: if surface == "mcp" {
                "contains idempotency_key".into()
            } else {
                "n/a".into()
            },
        });
    }
}

fn description_mentions_refusal(desc: &str, code: u16) -> bool {
    let needle_num = code.to_string();
    let needle_full = format!("FROB-REF-{code}");
    if desc.contains(&needle_full) {
        return true;
    }
    // Check token boundary for bare numeric code inside `Refusals (FROB-REF-): 720, 723, ...`.
    let bytes = desc.as_bytes();
    let nb = needle_num.as_bytes();
    for (idx, window) in bytes.windows(nb.len()).enumerate() {
        if window == nb {
            let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_digit();
            let right_ok = idx + nb.len() == bytes.len() || !bytes[idx + nb.len()].is_ascii_digit();
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

fn format_codes(codes: &[u16]) -> String {
    codes
        .iter()
        .map(|c| format!("FROB-REF-{c}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn format_annotations(a: super::expect::ExpectedAnnotations) -> String {
    format!(
        "read_only={},idempotent={},destructive={},open_world_hint={}",
        a.read_only, a.idempotent, a.destructive, a.open_world_hint
    )
}

// ---------------------------------------------------------------------------
// Live CLI + MCP surface collector (`frob-surface-diff parity`)
// ---------------------------------------------------------------------------

/// Configuration for a live parity run against real `frob` and `frob-mcp` binaries.
#[derive(Debug, Clone)]
pub struct LiveParityConfig {
    pub repo_root: PathBuf,
    pub registry_path: PathBuf,
    pub refusals_path: PathBuf,
    pub cluster: Option<String>,
    pub milestone: String,
    pub frob_bin: PathBuf,
    pub frob_mcp_bin: Option<PathBuf>,
    pub mcp_url: Option<String>,
    pub bearer_token: Option<String>,
    pub configuration: String,
    pub run_spot_checks: bool,
}

/// Drive the real `frob` and `frob-mcp` surfaces and produce a `frob.verbs.parity/1` record.
pub fn run_live_parity(cfg: &LiveParityConfig) -> Result<ParityRecord, String> {
    let doc = super::load_registry(&cfg.registry_path)?;
    let refusals_text = std::fs::read_to_string(&cfg.refusals_path)
        .map_err(|e| format!("read {}: {e}", cfg.refusals_path.display()))?;
    let refusals = RefusalRegistry::from_bytes(refusals_text.as_bytes())
        .map_err(|e| format!("parse refusals registry: {e}"))?;

    // Collect CLI surface via real `frob` binary.
    let mut cli = collect_cli_surface(&cfg.frob_bin, &doc, cfg.cluster.as_deref())?;

    // Collect raw input schemas from `schemas/verbs/` (with `schemas/` fallback, matching
    // `crates/frob-verbs/build.rs`) for independent NJL-01 expectation derivation.
    let raw_input_schemas = load_raw_input_schemas(&cfg.repo_root, &doc);
    let identities =
        load_identities(&cfg.repo_root.join("fixtures/verbs/identities.toml")).unwrap_or_default();

    // Collect MCP surface over stdio and/or loopback HTTP.
    let mut mcp_snap: Option<McpSurfaceSnapshot> = None;
    let mut probes = Vec::new();
    let mut mcp_clients: Vec<McpClient> = Vec::new();

    if let Some(ref bin) = cfg.frob_mcp_bin {
        let mut client = McpClient::spawn_stdio(bin, &["--clusters", "all"])?;
        let _ = client.initialize()?;
        mcp_clients.push(client);
    }
    if let Some(ref url) = cfg.mcp_url {
        let mut client = McpClient::connect_loopback_http(url, cfg.bearer_token.clone())?;
        let _ = client.initialize()?;
        mcp_clients.push(client);
    }

    let filter_tags = cfg.cluster.as_ref().map(|c| vec![format!("cluster:{c}")]);

    for client in &mut mcp_clients {
        let tools = client.list_tools(filter_tags.as_deref())?;
        let unknown_probe = client.call_tool("__frob_nonexistent_verb_probe__", obj(vec![]))?;
        let tname = client.transport_name().to_owned();
        match &mut mcp_snap {
            None => {
                mcp_snap = Some(McpSurfaceSnapshot {
                    transports: vec![tname],
                    tools,
                    unknown_tool_probe: Some(unknown_probe),
                });
            }
            Some(existing) => {
                existing.transports.push(tname.clone());
                // Verify second transport (e.g. HTTP vs stdio) serves identical tool descriptors
                // and obeys the exact `-32602 Unknown tool` refusal contract.
                let first_map: BTreeMap<&str, &McpToolInfo> = existing
                    .tools
                    .iter()
                    .map(|t| (t.name.as_str(), t))
                    .collect();
                let second_map: BTreeMap<&str, &McpToolInfo> =
                    tools.iter().map(|t| (t.name.as_str(), t)).collect();
                if first_map != second_map {
                    let first_names: BTreeSet<&str> = first_map.keys().copied().collect();
                    let second_names: BTreeSet<&str> = second_map.keys().copied().collect();
                    return Err(format!(
                        "MCP transport `{tname}` disagreed with `{}` on tools/list descriptors (names: {:?} vs {:?})",
                        existing
                            .transports
                            .first()
                            .map_or("primary", String::as_str),
                        first_names,
                        second_names
                    ));
                }
                match &unknown_probe {
                    McpCallOutcome::JsonRpcError { code, message }
                        if *code == -32602
                            && message.to_ascii_lowercase().contains("unknown tool") => {}
                    other => {
                        return Err(format!(
                            "MCP transport `{tname}` failed unknown-tool probe: expected JSON-RPC -32602 Unknown tool, observed {other:?}"
                        ));
                    }
                }
            }
        }
    }

    // Behavioural spot checks on CLI (and first MCP client if connected).
    if cfg.run_spot_checks {
        cli.unknown_verb_probe = Some(run_cli_probe(
            &cfg.frob_bin,
            &["__frob_nonexistent_verb_probe__", "--json"],
        )?);

        let build_m = parse_milestone_num(&cfg.milestone).unwrap_or(0);
        for row in doc.rows_for_cluster(cfg.cluster.as_deref()) {
            let mut path = verb_to_cli_path(&row.name);
            path.push("--__frob_misspelt_param__".into());
            path.push("1".into());
            path.push("--json".into());
            let cli_misspelt = run_cli_probe_vec(&cfg.frob_bin, &path)?;

            let mcp_misspelt = if let Some(client) = mcp_clients.first_mut() {
                let outcome = client.call_tool(
                    &verb_to_mcp_tool(&row.name),
                    obj(vec![("__frob_misspelt_param__", JsonValue::Bool(true))]),
                )?;
                Some(extract_mcp_refusal(&outcome))
            } else {
                None
            };

            let linked = cli.linked_by_verb.get(&row.name).copied().unwrap_or(false);
            let cli_missing_key = if matches!(row.kind, VerbKind::Run | VerbKind::Mutate) {
                if build_m == 0 {
                    // M0 skips missing-key enforcement (N32a-09); avoid executing a linked run verb.
                    Some((0, None))
                } else {
                    let mk_path =
                        example_probe_argv(row, &identities, &cfg.milestone, linked, true);
                    Some(run_cli_probe_vec(&cfg.frob_bin, &mk_path)?)
                }
            } else {
                None
            };

            let cli_handler_probe = if cli.linked_by_verb.get(&row.name) == Some(&false) {
                let h_path = example_probe_argv(row, &identities, &cfg.milestone, false, false);
                Some(run_cli_probe_vec(&cfg.frob_bin, &h_path)?)
            } else {
                None
            };

            probes.push(BehaviouralProbe {
                verb: row.name.clone(),
                cli_misspelt: Some(cli_misspelt),
                mcp_misspelt,
                cli_missing_key,
                cli_handler_probe,
            });
        }
    }

    Ok(compare_surfaces(
        &doc,
        &refusals,
        &raw_input_schemas,
        cfg.cluster.as_deref(),
        &cfg.milestone,
        &cfg.configuration,
        &cli,
        mcp_snap.as_ref(),
        &probes,
    ))
}

fn collect_cli_surface(
    frob_bin: &Path,
    doc: &RegistryDoc,
    cluster: Option<&str>,
) -> Result<CliSurfaceSnapshot, String> {
    let mut snap = CliSurfaceSnapshot::default();

    // 1. `frob robot-docs --json` -> set C
    let (exit, env) = run_frob_envelope(frob_bin, &["robot-docs", "--json"])?;
    if exit != 0 {
        return Err(format!("`frob robot-docs --json` exited {exit}"));
    }
    if let Some(verbs) = env.pointer("/result/verbs").and_then(JsonValue::as_array) {
        for v in verbs {
            if let Some(name) = v.pointer("/entry/name").and_then(JsonValue::as_str) {
                snap.listed_verbs.insert(name.to_owned());
            }
        }
    }

    // 2. `frob capabilities --json` -> linked status per verb
    let (cap_exit, cap_env) = run_frob_envelope(frob_bin, &["capabilities", "--json"])?;
    if cap_exit != 0 {
        return Err(format!("`frob capabilities --json` exited {cap_exit}"));
    }
    if let Some(caps) = cap_env
        .pointer("/result/capabilities")
        .and_then(JsonValue::as_array)
    {
        for c in caps {
            if let (Some(v), Some(linked)) = (
                c.get("verb").and_then(JsonValue::as_str),
                c.get("linked").and_then(JsonValue::as_bool),
            ) {
                snap.linked_by_verb.insert(v.to_owned(), linked);
            }
        }
    }

    // 3. Per-verb `frob <cli path> --help --json`
    for row in doc.rows_for_cluster(cluster) {
        let mut args = verb_to_cli_path(&row.name);
        args.push("--help".into());
        args.push("--json".into());
        let (hexit, henv) = run_frob_envelope_vec(frob_bin, &args)?;
        if hexit != 0 {
            return Err(format!("`frob {} --help --json` exited {hexit}", row.name));
        }
        let result = henv
            .get("result")
            .ok_or_else(|| format!("help envelope for `{}` missing `result`", row.name))?;
        let entry_name = result
            .pointer("/entry/name")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_owned();
        let input_schema = result
            .get("input_schema")
            .cloned()
            .unwrap_or_else(|| obj(vec![]));
        let output_schema = result
            .get("output_schema")
            .cloned()
            .unwrap_or_else(|| obj(vec![]));
        let refusals = result
            .get("refusals")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        item.get("code")
                            .and_then(JsonValue::as_str)
                            .and_then(|s| s.strip_prefix("FROB-REF-"))
                            .and_then(|n| n.parse::<u16>().ok())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let examples = result
            .get("examples")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        snap.help_by_verb.insert(
            row.name.clone(),
            CliVerbHelp {
                verb: row.name.clone(),
                entry_name,
                input_schema,
                output_schema,
                refusals,
                examples,
            },
        );
    }

    Ok(snap)
}

/// Build CLI arguments for behavioural spot checks from the verb's first registry example.
///
/// Substitutes abbreviated identities (`substitute_example_identities`) so unlinked verbs
/// pass Step 2 schema validation and reach Step 6 (`FROB-REF-724`, exit 5), preserving the
/// N32a-04 7-step dispatch pipeline order where argument validation precedes handler lookup.
#[must_use]
pub fn example_probe_argv(
    row: &VerbRow,
    identities: &[IdentityRow],
    milestone: &str,
    verb_implemented: bool,
    strip_key: bool,
) -> Vec<String> {
    let mut argv = if let Some(example) = row.examples.first() {
        let resolved = substitute_example_identities(
            &row.name,
            example,
            identities,
            milestone,
            verb_implemented,
            None,
        )
        .map_or_else(|_| example.clone(), |sub| sub.resolved);
        let mut tokens = resolved.split_whitespace();
        let mut out = Vec::new();
        if let Some(first) = tokens.next()
            && first != "frob"
        {
            out.push(first.to_owned());
        }
        while let Some(tok) = tokens.next() {
            if strip_key {
                if tok == "--key" || tok == "--idempotency-key" {
                    let _ = tokens.next();
                    continue;
                }
                if tok.starts_with("--key=") || tok.starts_with("--idempotency-key=") {
                    continue;
                }
            }
            out.push(tok.to_owned());
        }
        out
    } else {
        verb_to_cli_path(&row.name)
    };

    if !argv.iter().any(|t| t == "--json") {
        argv.push("--json".to_owned());
    }
    argv
}

/// Load raw verb input schemas from `schemas/verbs/` (with `schemas/` and
/// `crates/frob-verbs/schemas/` fallbacks, matching `crates/frob-verbs/build.rs`).
#[must_use]
pub fn load_raw_input_schemas(repo_root: &Path, doc: &RegistryDoc) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let search_dirs = [
        repo_root.join("schemas/verbs"),
        repo_root.join("schemas"),
        repo_root.join("crates/frob-verbs/schemas"),
    ];
    for row in &doc.rows {
        let filename = format!("{}.json", row.input_schema.replace('/', "."));
        for dir in &search_dirs {
            let p = dir.join(&filename);
            if let Ok(txt) = std::fs::read_to_string(&p) {
                map.insert(row.name.clone(), txt);
                break;
            }
        }
    }
    map
}

pub(crate) fn run_frob_envelope(
    frob_bin: &Path,
    args: &[&str],
) -> Result<(i32, JsonValue), String> {
    let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    run_frob_envelope_vec(frob_bin, &owned)
}

pub(crate) fn run_frob_envelope_vec(
    frob_bin: &Path,
    args: &[String],
) -> Result<(i32, JsonValue), String> {
    let output = Command::new(frob_bin)
        .args(args)
        .output()
        .map_err(|e| format!("failed to execute `{}`: {e}", frob_bin.display()))?;
    let exit = output.status.code().unwrap_or(9);
    if exit == 1 {
        return Err(format!(
            "INV-TETHER-02 violation: `{}` emitted forbidden exit code 1",
            frob_bin.display()
        ));
    }
    let stdout = String::from_utf8(output.stdout)
        .map_err(|_| "frob stdout was not valid UTF-8".to_owned())?;
    let env = parse_single_envelope_stream(&stdout)?;
    Ok((exit, env))
}

fn run_cli_probe(frob_bin: &Path, args: &[&str]) -> Result<(i32, Option<String>), String> {
    let (exit, env) = run_frob_envelope(frob_bin, args)?;
    let code = env
        .pointer("/refusal/code")
        .and_then(JsonValue::as_str)
        .map(str::to_owned);
    Ok((exit, code))
}

fn run_cli_probe_vec(frob_bin: &Path, args: &[String]) -> Result<(i32, Option<String>), String> {
    let (exit, env) = run_frob_envelope_vec(frob_bin, args)?;
    let code = env
        .pointer("/refusal/code")
        .and_then(JsonValue::as_str)
        .map(str::to_owned);
    Ok((exit, code))
}

fn extract_mcp_refusal(outcome: &McpCallOutcome) -> (bool, Option<String>) {
    match outcome {
        McpCallOutcome::JsonRpcError { code, .. } => (true, Some(format!("JSONRPC:{code}"))),
        McpCallOutcome::ToolResult {
            is_error, envelope, ..
        } => {
            let code = envelope
                .as_ref()
                .and_then(|e| e.pointer("/refusal/code"))
                .and_then(JsonValue::as_str)
                .map(str::to_owned);
            (*is_error, code)
        }
    }
}

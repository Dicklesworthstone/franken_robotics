#![deny(unsafe_code)]

//! Check C: Canonical help-schema golden snapshots (`fixtures/golden/verbs/<cluster>/<verb>.help.json`)
//! with additive vs breaking classification and major-version update guard (`NJL-02`, `GATE-TETHER-02`).
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::e2e::json::{JsonValue, obj};

use super::parity::run_frob_envelope_vec;
use super::{RegistryDoc, VerbRow, parse_json_strict, to_canonical_json, verb_to_cli_path};

/// Classification of a difference between an existing snapshot and freshly emitted help JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotChange {
    Identical,
    Additive(Vec<String>),
    Breaking(Vec<String>),
}

impl SnapshotChange {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Identical => "identical",
            Self::Additive(_) => "additive",
            Self::Breaking(_) => "breaking",
        }
    }
}

/// Per-verb snapshot check/update outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerbSnapshotOutcome {
    pub verb: String,
    pub path: PathBuf,
    pub status: String,
    pub details: Vec<String>,
}

/// Summary report of `frob-surface-diff snapshot --check|--update`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotReport {
    pub mode: String,
    pub cluster: String,
    pub checked: usize,
    pub diffs: usize,
    pub outcomes: Vec<VerbSnapshotOutcome>,
}

impl SnapshotReport {
    #[must_use]
    pub const fn is_clean(&self) -> bool {
        self.diffs == 0
    }

    #[must_use]
    pub fn to_json_value(&self) -> JsonValue {
        obj(vec![
            ("schema", JsonValue::String("frob.verbs.snapshot/1".into())),
            ("mode", JsonValue::String(self.mode.clone())),
            ("cluster", JsonValue::String(self.cluster.clone())),
            ("checked", JsonValue::Number(self.checked.to_string())),
            ("diffs", JsonValue::Number(self.diffs.to_string())),
            (
                "outcomes",
                JsonValue::Array(
                    self.outcomes
                        .iter()
                        .map(|o| {
                            obj(vec![
                                ("verb", JsonValue::String(o.verb.clone())),
                                (
                                    "path",
                                    JsonValue::String(o.path.to_string_lossy().into_owned()),
                                ),
                                ("status", JsonValue::String(o.status.clone())),
                                (
                                    "details",
                                    JsonValue::Array(
                                        o.details.iter().cloned().map(JsonValue::String).collect(),
                                    ),
                                ),
                            ])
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

/// Compute the golden snapshot path `golden_dir/<cluster>/<short_verb>.help.json`.
#[must_use]
pub fn snapshot_path(golden_dir: &Path, row: &VerbRow) -> PathBuf {
    let short = row
        .name
        .strip_prefix(&format!("{}.", row.cluster))
        .unwrap_or(&row.name);
    golden_dir
        .join(&row.cluster)
        .join(format!("{short}.help.json"))
}

/// Extract the canonical help `result` object from either a full `frob.envelope/1` wrapper
/// or a bare `result` object (`{entry, input_schema, output_schema, refusals, examples}`).
pub fn extract_help_result(doc: &JsonValue) -> Result<&JsonValue, String> {
    if doc.get("schema").and_then(JsonValue::as_str) == Some("frob.envelope/1") {
        doc.get("result")
            .ok_or_else(|| "frob.envelope/1 snapshot missing `result` member".to_owned())
    } else {
        Ok(doc)
    }
}

/// Produce D0 canonical bytes (keys sorted by Unicode code point, no insignificant whitespace)
/// for a help `result` JSON object.
pub fn canonical_snapshot_bytes(help_result: &JsonValue) -> Result<String, String> {
    to_canonical_json(help_result).map_err(|e| format!("canonical snapshot encoding failed: {e}"))
}

/// Parse the trailing major schema version from an identifier like `frob.wm.load.out/2`.
#[must_use]
pub fn schema_major_version(id: &str) -> Option<u32> {
    id.rsplit_once('/')?.1.parse::<u32>().ok()
}

/// Classify a change between `old_result` and `new_result` as `Identical`, `Additive`, or `Breaking`.
pub fn classify_snapshot_change(
    old_result: &JsonValue,
    new_result: &JsonValue,
) -> Result<SnapshotChange, String> {
    let old_canon = canonical_snapshot_bytes(old_result)?;
    let new_canon = canonical_snapshot_bytes(new_result)?;
    if old_canon == new_canon {
        return Ok(SnapshotChange::Identical);
    }

    let mut breaking = Vec::new();
    let mut additive = Vec::new();

    // 1. Entry identity: name or kind changed -> breaking.
    let old_name = old_result
        .pointer("/entry/name")
        .and_then(JsonValue::as_str);
    let new_name = new_result
        .pointer("/entry/name")
        .and_then(JsonValue::as_str);
    if old_name != new_name {
        breaking.push(format!("entry.name changed: {old_name:?} -> {new_name:?}"));
    }
    let old_kind = old_result
        .pointer("/entry/kind")
        .and_then(JsonValue::as_str);
    let new_kind = new_result
        .pointer("/entry/kind")
        .and_then(JsonValue::as_str);
    if old_kind != new_kind {
        breaking.push(format!("entry.kind changed: {old_kind:?} -> {new_kind:?}"));
    }

    // 2. Input schema properties & required.
    let old_in = old_result.get("input_schema");
    let new_in = new_result.get("input_schema");
    diff_object_properties("input_schema", old_in, new_in, &mut breaking, &mut additive);

    let old_req = required_set(old_in);
    let new_req = required_set(new_in);
    for added_req in new_req.difference(&old_req) {
        breaking.push(format!("new required input property `{added_req}`"));
    }

    // 3. Output schema result properties (`$defs.result` inside `frob.envelope/1`, or direct object).
    let old_out = output_result_schema(old_result.get("output_schema"));
    let new_out = output_result_schema(new_result.get("output_schema"));
    diff_object_properties(
        "output_schema.result",
        old_out,
        new_out,
        &mut breaking,
        &mut additive,
    );

    // 4. Refusals: removing an existing refusal code is breaking; adding is additive.
    let old_refs = refusal_code_set(old_result.get("refusals"));
    let new_refs = refusal_code_set(new_result.get("refusals"));
    for removed in old_refs.difference(&new_refs) {
        breaking.push(format!("removed refusal code `{removed}`"));
    }
    for added in new_refs.difference(&old_refs) {
        additive.push(format!("appended refusal code `{added}`"));
    }

    // 5. Examples: adding is additive.
    let old_ex_len = old_result
        .get("examples")
        .and_then(JsonValue::as_array)
        .map_or(0, <[JsonValue]>::len);
    let new_ex_len = new_result
        .get("examples")
        .and_then(JsonValue::as_array)
        .map_or(0, <[JsonValue]>::len);
    if new_ex_len > old_ex_len {
        additive.push(format!("added {} example(s)", new_ex_len - old_ex_len));
    }

    if !breaking.is_empty() {
        Ok(SnapshotChange::Breaking(breaking))
    } else {
        if additive.is_empty() {
            additive.push("additive metadata/description change".into());
        }
        Ok(SnapshotChange::Additive(additive))
    }
}

/// Update one golden snapshot file on disk, refusing breaking changes unless the major version
/// in `input_schema` or `output_schema` was raised (preserving the old file as `*.help.v<N>.json`).
pub fn apply_snapshot_update(
    path: &Path,
    new_result: &JsonValue,
) -> Result<SnapshotChange, String> {
    let new_canon = canonical_snapshot_bytes(new_result)?;
    if !path.is_file() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
        fs::write(path, format!("{new_canon}\n"))
            .map_err(|e| format!("write {}: {e}", path.display()))?;
        return Ok(SnapshotChange::Additive(vec![
            "created new snapshot".into(),
        ]));
    }

    let old_raw = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let old_doc = parse_json_strict(&old_raw)?;
    let old_result = extract_help_result(&old_doc)?;
    let change = classify_snapshot_change(old_result, new_result)?;

    match &change {
        SnapshotChange::Identical => Ok(change),
        SnapshotChange::Additive(_) => {
            fs::write(path, format!("{new_canon}\n"))
                .map_err(|e| format!("write {}: {e}", path.display()))?;
            Ok(change)
        }
        SnapshotChange::Breaking(reasons) => {
            let old_in_v = old_result
                .pointer("/entry/input_schema")
                .and_then(JsonValue::as_str)
                .and_then(schema_major_version)
                .unwrap_or(1);
            let new_in_v = new_result
                .pointer("/entry/input_schema")
                .and_then(JsonValue::as_str)
                .and_then(schema_major_version)
                .unwrap_or(1);
            let old_out_v = old_result
                .pointer("/entry/output_schema")
                .and_then(JsonValue::as_str)
                .and_then(schema_major_version)
                .unwrap_or(1);
            let new_out_v = new_result
                .pointer("/entry/output_schema")
                .and_then(JsonValue::as_str)
                .and_then(schema_major_version)
                .unwrap_or(1);

            if new_in_v > old_in_v || new_out_v > old_out_v {
                let old_ver = old_in_v.max(old_out_v);
                let stem = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.strip_suffix(".help.json"))
                    .unwrap_or("snapshot");
                let archive = path.with_file_name(format!("{stem}.help.v{old_ver}.json"));
                fs::write(&archive, &old_raw)
                    .map_err(|e| format!("write archive {}: {e}", archive.display()))?;
                fs::write(path, format!("{new_canon}\n"))
                    .map_err(|e| format!("write {}: {e}", path.display()))?;
                Ok(change)
            } else {
                Err(format!(
                    "refusing snapshot --update on `{}`: breaking change without major schema version bump: {}",
                    path.display(),
                    reasons.join("; ")
                ))
            }
        }
    }
}

/// Run `snapshot --check` or `snapshot --update` against a live `frob` binary.
pub fn run_live_snapshot(
    doc: &RegistryDoc,
    cluster: Option<&str>,
    golden_dir: &Path,
    frob_bin: &Path,
    update: bool,
) -> Result<SnapshotReport, String> {
    let rows = doc.rows_for_cluster(cluster);
    let mut outcomes = Vec::with_capacity(rows.len());
    let mut diffs = 0usize;

    for row in &rows {
        let mut args = verb_to_cli_path(&row.name);
        args.push("--help".into());
        args.push("--json".into());
        let (exit, env) = run_frob_envelope_vec(frob_bin, &args)?;
        if exit != 0 {
            return Err(format!("`frob {} --help --json` exited {exit}", row.name));
        }
        let actual_result = extract_help_result(&env)?;
        let path = snapshot_path(golden_dir, row);

        if update {
            match apply_snapshot_update(&path, actual_result) {
                Ok(change) => {
                    let details = match &change {
                        SnapshotChange::Identical => Vec::new(),
                        SnapshotChange::Additive(d) | SnapshotChange::Breaking(d) => d.clone(),
                    };
                    outcomes.push(VerbSnapshotOutcome {
                        verb: row.name.clone(),
                        path,
                        status: change.as_str().to_owned(),
                        details,
                    });
                }
                Err(reason) => {
                    diffs += 1;
                    outcomes.push(VerbSnapshotOutcome {
                        verb: row.name.clone(),
                        path,
                        status: "refused-breaking".to_owned(),
                        details: vec![reason],
                    });
                }
            }
        } else if !path.is_file() {
            diffs += 1;
            outcomes.push(VerbSnapshotOutcome {
                verb: row.name.clone(),
                path,
                status: "missing".to_owned(),
                details: vec!["golden snapshot file missing".into()],
            });
        } else {
            let old_raw = fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
            let old_doc = parse_json_strict(&old_raw)?;
            let old_result = extract_help_result(&old_doc)?;
            let change = classify_snapshot_change(old_result, actual_result)?;
            match change {
                SnapshotChange::Identical => {
                    // For native result-only snapshots, also enforce exact raw byte identity
                    // (ignoring optional single trailing newline).
                    if old_doc.get("schema").and_then(JsonValue::as_str) != Some("frob.envelope/1")
                    {
                        let expected_bytes = canonical_snapshot_bytes(actual_result)?;
                        let disk_trimmed = std::str::from_utf8(&old_raw)
                            .unwrap_or("")
                            .trim_end_matches('\n');
                        if disk_trimmed != expected_bytes {
                            diffs += 1;
                            outcomes.push(VerbSnapshotOutcome {
                                verb: row.name.clone(),
                                path,
                                status: "non-canonical-bytes".to_owned(),
                                details: vec!["snapshot bytes are not D0 canonical".into()],
                            });
                            continue;
                        }
                    }
                    outcomes.push(VerbSnapshotOutcome {
                        verb: row.name.clone(),
                        path,
                        status: "identical".to_owned(),
                        details: Vec::new(),
                    });
                }
                SnapshotChange::Additive(d) => {
                    diffs += 1;
                    outcomes.push(VerbSnapshotOutcome {
                        verb: row.name.clone(),
                        path,
                        status: "additive".to_owned(),
                        details: d,
                    });
                }
                SnapshotChange::Breaking(d) => {
                    diffs += 1;
                    outcomes.push(VerbSnapshotOutcome {
                        verb: row.name.clone(),
                        path,
                        status: "breaking".to_owned(),
                        details: d,
                    });
                }
            }
        }
    }

    Ok(SnapshotReport {
        mode: if update {
            "update".into()
        } else {
            "check".into()
        },
        cluster: cluster.unwrap_or("all").to_owned(),
        checked: rows.len(),
        diffs,
        outcomes,
    })
}

fn diff_object_properties(
    prefix: &str,
    old_schema: Option<&JsonValue>,
    new_schema: Option<&JsonValue>,
    breaking: &mut Vec<String>,
    additive: &mut Vec<String>,
) {
    let old_props = prop_map(old_schema);
    let new_props = prop_map(new_schema);

    for (name, old_prop) in &old_props {
        match new_props.get(name) {
            None => breaking.push(format!("{prefix}: removed or renamed property `{name}`")),
            Some(new_prop) => {
                let old_ty = old_prop.get("type");
                let new_ty = new_prop.get("type");
                if old_ty != new_ty {
                    breaking.push(format!(
                        "{prefix}: property `{name}` changed type from {:?} to {:?}",
                        old_ty.map(JsonValue::to_json_string),
                        new_ty.map(JsonValue::to_json_string)
                    ));
                }
            }
        }
    }
    for name in new_props.keys() {
        if !old_props.contains_key(name) {
            additive.push(format!("{prefix}: added optional property `{name}`"));
        }
    }
}

fn prop_map(schema: Option<&JsonValue>) -> BTreeMap<&str, &JsonValue> {
    schema
        .and_then(|s| s.get("properties"))
        .and_then(JsonValue::as_object)
        .map(|pairs| pairs.iter().map(|(k, v)| (k.as_str(), v)).collect())
        .unwrap_or_default()
}

fn required_set(schema: Option<&JsonValue>) -> BTreeSet<String> {
    schema
        .and_then(|s| s.get("required"))
        .and_then(JsonValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(JsonValue::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn output_result_schema(output_schema: Option<&JsonValue>) -> Option<&JsonValue> {
    let os = output_schema?;
    os.pointer("/$defs/result").or(Some(os))
}

fn refusal_code_set(refusals: Option<&JsonValue>) -> BTreeSet<String> {
    refusals
        .and_then(JsonValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    item.get("code")
                        .and_then(JsonValue::as_str)
                        .or_else(|| item.as_str())
                        .map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default()
}

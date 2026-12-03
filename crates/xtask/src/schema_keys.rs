//! Reader-against-schema key agreement engine (`N34x-03`, §34.5, §34.8, §34.9, §34.12).
//!
//! Each strict reader (`check_contracts`, `demo_reader`, `format_reader`) exposes a
//! compile-time `pub const KEYS: &[KeySpec]` table that drives its key dispatch.
//! This module extracts every property path and requiredness from a hand-written
//! JSON Schema (`frob_core::json`) and verifies the four clauses of `N34x-03`:
//!
//! 1. Every key path in `KEYS` is a property of the schema with the same requiredness.
//! 2. Every property of the schema is present in `KEYS` (no dead schema properties).
//! 3. Every object level in the schema refuses unknown keys (`additionalProperties: false`
//!    or a typed map subschema; open objects where `additionalProperties` is missing or
//!    `true` fail).
//! 4. Every `owner` in `KEYS` names a bead key in the commit's bead export when present
//!    (cleanly skipped and reported as skipped outside a tracker checkout).
//!
//! Determinism class D0; zero `unsafe`; prints nothing (rule L-7).

#![deny(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;

use frob_core::json::{Json, Limits, admit};

/// One key entry exposed by a strict schema-backed reader (`N34x-03` step 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeySpec {
    /// Dotted path from document root; array items use `[]`, typed map values use `.*`.
    pub path: &'static str,
    /// Whether the key is unconditionally required at its enclosing object level.
    pub required: bool,
    /// Bead key that introduced this key (e.g. `"BD-002"`, `"N34x-03"`, `"N34x-02"`).
    pub owner: &'static str,
}

/// Reader availability passed to [`check_schema_keys`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReaderSpec<'a> {
    /// An active reader exposing its `KEYS` table.
    Active(&'a [KeySpec]),
    /// A file kind whose schema exists before its reader has landed.
    Pending(&'a str),
}

/// Whether Clause 4 (owner bead key existence) is enforced or skipped.
#[derive(Debug, Clone, Copy)]
pub enum OwnerAuditMode<'a> {
    /// Tracker export absent; skip Clause 4 and record `owners_checked = false`.
    Skip,
    /// Enforce that every `KeySpec::owner` appears in this bead key set.
    BeadKeys(&'a BTreeSet<String>),
}

/// One failure emitted by [`check_schema_keys`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgreementFailure {
    /// Clause number (`1`..=`4`, or `0` for schema parse / pending-reader errors).
    pub clause: u8,
    pub file_kind: String,
    pub path: String,
    pub detail: String,
}

impl fmt::Display for AgreementFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[clause {}] {}: `{}`: {}",
            self.clause, self.file_kind, self.path, self.detail
        )
    }
}

/// Result returned when [`check_schema_keys`] succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgreementOutcome {
    /// Schema and reader key table agree on all checked clauses.
    Agreed {
        file_kind: String,
        schema_keys: usize,
        table_keys: usize,
        owners_checked: bool,
    },
    /// Reader is still pending and the current milestone precedes the M1 exit (`M0`).
    Pending {
        file_kind: String,
        milestone: String,
    },
}

/// Extracted property map (`path -> required`) plus any Clause 3 open-object failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedSchema {
    pub keys: BTreeMap<String, bool>,
    pub open_object_failures: Vec<AgreementFailure>,
}

/// Extract all property paths, requiredness flags, and Clause 3 open-object checks
/// from a JSON Schema byte slice (`N34x-03` step 4).
pub fn extract_schema_keys(
    file_kind: &str,
    schema_bytes: &[u8],
) -> Result<ExtractedSchema, AgreementFailure> {
    let doc = admit(schema_bytes, &Limits::default()).map_err(|err| AgreementFailure {
        clause: 0,
        file_kind: file_kind.to_owned(),
        path: "<schema>".to_owned(),
        detail: format!("failed to parse JSON schema: {err}"),
    })?;
    let root = &doc.root().value;
    let defs = root.get("$defs").and_then(|n| n.value.as_object());

    let mut keys = BTreeMap::new();
    let mut open_object_failures = Vec::new();
    let mut active_refs = BTreeSet::new();
    walk_schema(
        file_kind,
        root,
        defs,
        "",
        &mut keys,
        &mut open_object_failures,
        &mut active_refs,
    );

    Ok(ExtractedSchema {
        keys,
        open_object_failures,
    })
}

fn is_object_schema(node: &Json<'_>) -> bool {
    node.get("type").and_then(|n| n.value.as_str()) == Some("object")
        || node.get("properties").is_some()
}

fn direct_parent_path(path: &str) -> &str {
    match path.rfind('.') {
        Some(idx) => &path[..idx],
        None => "",
    }
}

fn container_key_path(parent: &str) -> &str {
    parent
        .strip_suffix("[]")
        .or_else(|| parent.strip_suffix(".*"))
        .unwrap_or(parent)
}

fn resolve_def<'a>(
    node: &'a Json<'a>,
    defs: Option<&'a [frob_core::json::Member<'a>]>,
) -> Option<(&'a str, &'a Json<'a>)> {
    let target = node.get("$ref")?.value.as_str()?;
    let def_name = target.strip_prefix("#/$defs/")?;
    let defs_members = defs?;
    let found = defs_members.iter().find(|m| m.name.as_str() == def_name)?;
    Some((def_name, &found.value.value))
}

fn walk_schema<'a>(
    file_kind: &str,
    node: &'a Json<'a>,
    defs: Option<&'a [frob_core::json::Member<'a>]>,
    prefix: &str,
    out: &mut BTreeMap<String, bool>,
    open_failures: &mut Vec<AgreementFailure>,
    active_refs: &mut BTreeSet<&'a str>,
) {
    // Follow local `#/$defs/<name>` references without infinite recursion.
    if let Some((def_name, target)) = resolve_def(node, defs) {
        if active_refs.insert(def_name) {
            walk_schema(
                file_kind,
                target,
                defs,
                prefix,
                out,
                open_failures,
                active_refs,
            );
            active_refs.remove(def_name);
        }
        return;
    }

    // Handle `oneOf` branches: merge property unions while requiring a property only if
    // EVERY object branch unconditionally requires it.
    if let Some(branches) = node.get("oneOf").and_then(|n| n.value.as_array()) {
        let mut branch_maps: Vec<BTreeMap<String, bool>> = Vec::with_capacity(branches.len());
        let mut has_object_branch = false;
        let mut has_array_of_object_branch = false;
        for br in branches {
            let resolved = resolve_def(&br.value, defs)
                .map(|(_, t)| t)
                .unwrap_or(&br.value);
            if is_object_schema(resolved) {
                has_object_branch = true;
            }
            if resolved.get("type").and_then(|n| n.value.as_str()) == Some("array")
                && let Some(items) = resolved.get("items")
            {
                let item_resolved = resolve_def(&items.value, defs)
                    .map(|(_, t)| t)
                    .unwrap_or(&items.value);
                if is_object_schema(item_resolved) {
                    has_array_of_object_branch = true;
                }
            }
        }

        // Single-or-array union of the same object record (e.g. `decision`: object | array<object>):
        // inspect the array branch's item schema under the same object prefix so keys are not duplicated.
        for br in branches {
            let mut local = BTreeMap::new();
            let resolved = resolve_def(&br.value, defs)
                .map(|(_, t)| t)
                .unwrap_or(&br.value);
            if has_object_branch
                && has_array_of_object_branch
                && resolved.get("type").and_then(|n| n.value.as_str()) == Some("array")
                && let Some(items) = resolved.get("items")
            {
                walk_schema(
                    file_kind,
                    &items.value,
                    defs,
                    prefix,
                    &mut local,
                    open_failures,
                    active_refs,
                );
            } else {
                walk_schema(
                    file_kind,
                    &br.value,
                    defs,
                    prefix,
                    &mut local,
                    open_failures,
                    active_refs,
                );
            }
            if !local.is_empty() {
                branch_maps.push(local);
            }
        }

        let mut all_paths = BTreeSet::new();
        for m in &branch_maps {
            for k in m.keys() {
                all_paths.insert(k.clone());
            }
        }
        for path in all_paths {
            let direct_parent = direct_parent_path(&path);
            let req = if direct_parent == prefix {
                // Direct property of the `oneOf` object: unconditionally required iff every branch requires it.
                !branch_maps.is_empty()
                    && branch_maps
                        .iter()
                        .all(|m| m.get(&path).copied().unwrap_or(false))
            } else {
                // Nested property inside a child object/array: required iff every branch defining its parent requires it.
                let container = container_key_path(direct_parent);
                let relevant: Vec<&BTreeMap<String, bool>> = branch_maps
                    .iter()
                    .filter(|m| m.contains_key(&path) || m.contains_key(container))
                    .collect();
                !relevant.is_empty()
                    && relevant
                        .iter()
                        .all(|m| m.get(&path).copied().unwrap_or(false))
            };
            out.entry(path)
                .and_modify(|e| *e = *e && req)
                .or_insert(req);
        }
        return;
    }

    if is_object_schema(node) {
        let obj_label = if prefix.is_empty() { "<root>" } else { prefix };
        match node.get("additionalProperties").map(|n| &n.value) {
            None => {
                open_failures.push(AgreementFailure {
                    clause: 3,
                    file_kind: file_kind.to_owned(),
                    path: obj_label.to_owned(),
                    detail: "object level omits `additionalProperties: false`".to_owned(),
                });
            }
            Some(ap) if ap.as_bool() == Some(true) => {
                open_failures.push(AgreementFailure {
                    clause: 3,
                    file_kind: file_kind.to_owned(),
                    path: obj_label.to_owned(),
                    detail: "object level sets `additionalProperties: true` (must be closed)"
                        .to_owned(),
                });
            }
            Some(ap) if ap.as_bool() == Some(false) => {}
            Some(ap_schema) => {
                // Typed map schema: validate its value schema recursively under `<prefix>.*`.
                let map_prefix = if prefix.is_empty() {
                    "*".to_owned()
                } else {
                    format!("{prefix}.*")
                };
                walk_schema(
                    file_kind,
                    ap_schema,
                    defs,
                    &map_prefix,
                    out,
                    open_failures,
                    active_refs,
                );
            }
        }

        let required_set: BTreeSet<&str> = node
            .get("required")
            .and_then(|n| n.value.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|it| it.value.as_str())
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();

        if let Some(props) = node.get("properties").and_then(|n| n.value.as_object()) {
            for prop in props {
                let prop_name = prop.name.as_str();
                let child_path = if prefix.is_empty() {
                    prop_name.to_owned()
                } else {
                    format!("{prefix}.{prop_name}")
                };
                let is_req = required_set.contains(prop_name);
                out.insert(child_path.clone(), is_req);
                walk_schema(
                    file_kind,
                    &prop.value.value,
                    defs,
                    &child_path,
                    out,
                    open_failures,
                    active_refs,
                );
            }
        }
        return;
    }

    if node.get("type").and_then(|n| n.value.as_str()) == Some("array")
        && let Some(items) = node.get("items")
    {
        let item_prefix = format!("{prefix}[]");
        walk_schema(
            file_kind,
            &items.value,
            defs,
            &item_prefix,
            out,
            open_failures,
            active_refs,
        );
    }
}

/// Check agreement between one hand-written JSON schema and one reader key table
/// across all four clauses of `N34x-03`.
pub fn check_schema_keys(
    file_kind: &str,
    schema_bytes: &[u8],
    reader: ReaderSpec<'_>,
    milestone: &str,
    owners: OwnerAuditMode<'_>,
) -> Result<AgreementOutcome, Vec<AgreementFailure>> {
    match reader {
        ReaderSpec::Pending(pending_kind) => {
            if milestone == "M0" {
                return Ok(AgreementOutcome::Pending {
                    file_kind: pending_kind.to_owned(),
                    milestone: milestone.to_owned(),
                });
            }
            Err(vec![AgreementFailure {
                clause: 0,
                file_kind: pending_kind.to_owned(),
                path: "<reader>".to_owned(),
                detail: format!(
                    "pending: {pending_kind} has a schema with no reader; permitted at M0 only, error at {milestone}"
                ),
            }])
        }
        ReaderSpec::Active(table) => {
            let extracted = extract_schema_keys(file_kind, schema_bytes).map_err(|e| vec![e])?;
            let mut failures = extracted.open_object_failures;

            let mut table_map: BTreeMap<&str, KeySpec> = BTreeMap::new();
            for &spec in table {
                if table_map.insert(spec.path, spec).is_some() {
                    failures.push(AgreementFailure {
                        clause: 1,
                        file_kind: file_kind.to_owned(),
                        path: spec.path.to_owned(),
                        detail: format!(
                            "duplicate key `{}` in reader table (owner `{}`)",
                            spec.path, spec.owner
                        ),
                    });
                }
            }

            // Clause 1: every table key must exist in the schema with the exact same requiredness.
            for spec in table_map.values() {
                match extracted.keys.get(spec.path) {
                    None => failures.push(AgreementFailure {
                        clause: 1,
                        file_kind: file_kind.to_owned(),
                        path: spec.path.to_owned(),
                        detail: format!(
                            "reader key `{}` (owner `{}`) is missing from schema",
                            spec.path, spec.owner
                        ),
                    }),
                    Some(&schema_req) if schema_req != spec.required => {
                        failures.push(AgreementFailure {
                            clause: 1,
                            file_kind: file_kind.to_owned(),
                            path: spec.path.to_owned(),
                            detail: format!(
                                "requiredness mismatch for `{}` (owner `{}`): reader says required={}, schema says required={schema_req}",
                                spec.path, spec.owner, spec.required
                            ),
                        });
                    }
                    Some(_) => {}
                }
            }

            // Clause 2: every property in the schema must exist in the reader table (no dead keys).
            for schema_path in extracted.keys.keys() {
                if !table_map.contains_key(schema_path.as_str()) {
                    failures.push(AgreementFailure {
                        clause: 2,
                        file_kind: file_kind.to_owned(),
                        path: schema_path.clone(),
                        detail: format!(
                            "schema property `{schema_path}` has no entry in reader key table (dead property)"
                        ),
                    });
                }
            }

            // Clause 4: every `owner` must name a bead key in the commit's bead export when present.
            let owners_checked = match owners {
                OwnerAuditMode::Skip => false,
                OwnerAuditMode::BeadKeys(known) => {
                    for spec in table_map.values() {
                        if !known.contains(spec.owner) {
                            failures.push(AgreementFailure {
                                clause: 4,
                                file_kind: file_kind.to_owned(),
                                path: spec.path.to_owned(),
                                detail: format!(
                                    "key `{}` owner `{}` is absent from the bead export",
                                    spec.path, spec.owner
                                ),
                            });
                        }
                    }
                    true
                }
            };

            if failures.is_empty() {
                Ok(AgreementOutcome::Agreed {
                    file_kind: file_kind.to_owned(),
                    schema_keys: extracted.keys.len(),
                    table_keys: table_map.len(),
                    owners_checked,
                })
            } else {
                Err(failures)
            }
        }
    }
}

/// Load known bead keys from `.beads/issues.jsonl` when present (`N34x-03` clause 4).
///
/// Returns `Ok(None)` cleanly outside a tracker checkout.
pub fn load_known_bead_keys_opt(repo_root: &Path) -> Result<Option<BTreeSet<String>>, String> {
    let path = repo_root.join(".beads").join("issues.jsonl");
    if !path.is_file() {
        return Ok(None);
    }
    let file =
        fs::File::open(&path).map_err(|e| format!("failed opening {}: {e}", path.display()))?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf = Vec::with_capacity(4096);
    let mut keys = BTreeSet::new();

    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| format!("failed reading {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        let prefix_len = buf.len().min(320);
        let prefix = std::str::from_utf8(&buf[..prefix_len]).unwrap_or("");
        let mut found = extract_bracket_key(prefix, &mut keys);
        found |= extract_json_str_field(prefix, "\"external_ref\":\"", &mut keys);
        let _ = extract_json_str_field(prefix, "\"id\":\"", &mut keys);

        if !found && let Ok(full) = std::str::from_utf8(&buf) {
            extract_bracket_key(full, &mut keys);
            extract_json_str_field(full, "\"external_ref\":\"", &mut keys);
            extract_json_str_field(full, "\"id\":\"", &mut keys);
        }
    }
    Ok(Some(keys))
}

fn extract_bracket_key(haystack: &str, keys: &mut BTreeSet<String>) -> bool {
    let Some(idx) = haystack.find("\"title\":\"[") else {
        return false;
    };
    let rest = &haystack[idx + "\"title\":\"[".len()..];
    let Some(end) = rest.find(']') else {
        return false;
    };
    let key = &rest[..end];
    if !key.is_empty() && key.len() <= 32 {
        keys.insert(key.to_owned());
        true
    } else {
        false
    }
}

fn extract_json_str_field(haystack: &str, needle: &str, keys: &mut BTreeSet<String>) -> bool {
    let Some(idx) = haystack.find(needle) else {
        return false;
    };
    let rest = &haystack[idx + needle.len()..];
    let Some(end) = rest.find('"') else {
        return false;
    };
    let val = &rest[..end];
    if !val.is_empty() && val.len() <= 64 {
        keys.insert(val.to_owned());
        true
    } else {
        false
    }
}

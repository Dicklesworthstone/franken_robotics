#![deny(unsafe_code)]

//! Spark Architecture Decision Record and mechanism tier register conformance suite (`N21a-03`).
//!
//! Run as `cargo test -p frob-conformance --test decisions` (or `cargo test -p frob-conformance decisions`).
//!
//! Covers all acceptance criteria and named tests of `N21a-03` plus Round-4 review note #1:
//! - `adr_files_complete`: ten ADR files (`ADR-SPARK-01..10`) with all seven required headings;
//!   `ADR-SPARK-01` carries status `unratified` and records FrankenSim's 50%/15% funding falsifier.
//! - `adr_enforcement_resolves`: every gate/kill/admission identifier resolves in `registries/gates.toml`,
//!   every `FROB-REF-*` code resolves in `registries/refusals.toml`, and `INV-SPARK-*`/`PO-SPARK-*`
//!   identifiers obey strict syntax (and live cross-checking once `N21c-27` populates Spark rows in
//!   `registries/invariants.toml`, per Round-4 review note #1).
//! - `tier_register_frontier_rows_have_kill_gates`: nineteen rows in `docs/spark/MECHANISMS.md`;
//!   every `[F]` and `[M]` row names a registered kill gate and a pilot bead (except the single
//!   `[M], reserved` fixed-point row which names its pilot and states why it has no kill gate),
//!   plus negative fixture with Metal's pilot removed.
//! - `tier_register_matches_decisions`: every ADR appears in at least one mechanism row's beads.
//! - `adr_status_mirrors_row`: every ADR file's `## Status` equals its `registries/decisions.toml`
//!   row's `status`, plus mismatch fixture naming both values.
//! - Negative controls: `adr_missing_heading_fails`, `adr_dangling_enforcement_fails`,
//!   `frontier_without_kill_gate_fails`.
//! - `spark_verbs_listed_exist`: `docs/spark/README.md` holds the complete ownership table and
//!   nine-verb schedule (M0/M2/M4), admission gates resolve in `registries/gates.toml`, and the
//!   verb-registry cross-checker validates both live `registries/verbs.toml` (once `VERBS-spark`
//!   lands per Round-4 review note #1) and positive/negative fixtures.
//! - `m2_kill_decision_adr_append_compatible`: verifies M2 exit review can append kill decisions
//!   (`ADR-KILL-KIR-M2.md`, `ADR-KILL-METAL-M2.md`, `ADR-KILL-BUCKET-M2.md`, `ADR-KILL-D1-M2.md`)
//!   using the same seven-heading ADR format and `N40-03` fields.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::register::parse_register_bytes;
use frob_core::registry::toml::{self, Fields, Value};

const DECISIONS_SCHEMA: &str = "frob.decisions/1";
const DECISIONS_TOML_PATH: &str = "registries/decisions.toml";
const DECISIONS_SCHEMA_PATH: &str = "schemas/registries/decisions.schema.json";
const MECHANISMS_MD_PATH: &str = "docs/spark/MECHANISMS.md";
const SPARK_README_PATH: &str = "docs/spark/README.md";
const KILL_TEMPLATE_PATH: &str = "docs/adr/TEMPLATE-KILL-DECISION.md";

const EXPECTED_ADR_IDS: &[&str] = &[
    "ADR-SPARK-01",
    "ADR-SPARK-02",
    "ADR-SPARK-03",
    "ADR-SPARK-04",
    "ADR-SPARK-05",
    "ADR-SPARK-06",
    "ADR-SPARK-07",
    "ADR-SPARK-08",
    "ADR-SPARK-09",
    "ADR-SPARK-10",
];

const REQUIRED_ADR_HEADINGS: &[&str] = &[
    "Status",
    "Decision",
    "Reason",
    "Alternatives rejected",
    "Enforcement",
    "Governed beads",
    "Revisit when",
];

const VALID_STATUSES: &[&str] = &[
    "accepted",
    "unratified",
    "ratified",
    "ratified-amended",
    "declined",
    "superseded by",
];

const OWNER_ONLY_STATUSES: &[&str] = &["ratified-amended", "declined", "superseded by"];

const EXPECTED_SPARK_VERBS: &[(&str, &str)] = &[
    ("spark.devices", "M0"),
    ("spark.fingerprint", "M0"),
    ("spark.probe", "M0"),
    ("spark.check", "M0"),
    ("spark.place", "M2"),
    ("spark.precompile", "M2"),
    ("spark.cache", "M2"),
    ("fleet.status", "M4"),
    ("fleet.plan", "M4"),
];

const EXPECTED_SPARK_ADMISSION_GATES: &[&str] = &["INT-CUDA-01", "INT-FT-01"];

const EXPECTED_SPARK_CRATES: &[&str] = &[
    "frob-kir",
    "frob-kernels",
    "derive/frob-derive",
    "spark/frob-spark-cuda",
    "spark/frob-spark-metal",
];

const EXPECTED_SPARK_RECORDS: &[&str] = &[
    "frob.kernel/1",
    "frob.kir/1",
    "frob.stepplan/1",
    "frob.fingerprint/1",
    "frob.placement/1",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct DecisionRow {
    id: String,
    doc: String,
    status: String,
    owner_ratified: bool,
    open_question: Option<String>,
    superseded_by: Option<String>,
    date: Option<String>,
    reference: Option<String>,
    enforcement: Vec<String>,
    beads: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MechanismRow {
    mechanism: String,
    tier: String,
    kill_gate: String,
    beads_cell: String,
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn read_text(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("failed reading {}: {e}", path.display()))
}

fn parse_str_array(fields: &mut Fields, key: &str, ctx: &str) -> Result<Vec<String>, String> {
    let items = fields
        .require_array(key)
        .map_err(|e| format!("{ctx}: {e}"))?;
    let mut out = Vec::with_capacity(items.len());
    for (idx, sp) in items.into_iter().enumerate() {
        match sp.value {
            Value::Str(s) if !s.trim().is_empty() => out.push(s),
            Value::Str(_) => return Err(format!("{ctx}.{key}[{idx}]: empty string")),
            other => {
                return Err(format!(
                    "{ctx}.{key}[{idx}]: expected string, got {}",
                    other.type_name()
                ));
            }
        }
    }
    if out.is_empty() {
        return Err(format!("{ctx}.{key}: must be non-empty"));
    }
    Ok(out)
}

fn parse_decisions_toml(bytes: &[u8]) -> Result<Vec<DecisionRow>, Vec<String>> {
    let root = toml::parse(bytes).map_err(|e| vec![format!("parse decisions.toml: {e}")])?;
    let mut top = Fields::new(root, "decisions.toml");
    let schema = top
        .require_str("schema")
        .map_err(|e| vec![format!("decisions.toml: {e}")])?;
    if schema != DECISIONS_SCHEMA {
        return Err(vec![format!(
            "decisions.toml: expected schema `{DECISIONS_SCHEMA}`, got `{schema}`"
        )]);
    }
    let raw_rows = top
        .require_array("decision")
        .map_err(|e| vec![format!("decisions.toml: {e}")])?;
    top.finish()
        .map_err(|e| vec![format!("decisions.toml: {e}")])?;

    let mut errors = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut rows = Vec::with_capacity(raw_rows.len());

    for (idx, sp) in raw_rows.into_iter().enumerate() {
        let ctx = format!("decision[{idx}]");
        let Value::Table(tbl) = sp.value else {
            errors.push(format!("{ctx}: expected table"));
            continue;
        };
        let mut f = Fields::new(tbl, ctx.clone());
        let id = match f.require_str("id") {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{ctx}: {e}"));
                continue;
            }
        };
        if !seen_ids.insert(id.clone()) {
            errors.push(format!("{id}: duplicate decision id"));
        }
        let doc = match f.require_str("doc") {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{id}: {e}"));
                continue;
            }
        };
        let status = match f.require_str("status") {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{id}: {e}"));
                continue;
            }
        };
        if !VALID_STATUSES.contains(&status.as_str()) {
            errors.push(format!("{id}: invalid status `{status}`"));
        }
        let owner_ratified = match f.opt_bool("owner_ratified") {
            Ok(v) => v.unwrap_or(false),
            Err(e) => {
                errors.push(format!("{id}: {e}"));
                false
            }
        };
        if OWNER_ONLY_STATUSES.contains(&status.as_str()) && !owner_ratified {
            errors.push(format!(
                "{id}: status `{status}` is only permitted on an owner-ratified decision"
            ));
        }
        let open_question = match f.opt_str("open_question") {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{id}: {e}"));
                None
            }
        };
        let superseded_by = match f.opt_str("superseded_by") {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{id}: {e}"));
                None
            }
        };
        let date = match f.opt_str("date") {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{id}: {e}"));
                None
            }
        };
        let reference = match f.opt_str("reference") {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{id}: {e}"));
                None
            }
        };
        if let Err(e) = f.opt_array("amendments") {
            errors.push(format!("{id}: {e}"));
        }
        if owner_ratified
            && matches!(
                status.as_str(),
                "ratified" | "ratified-amended" | "declined"
            )
            && reference.as_deref().unwrap_or("").trim().is_empty()
        {
            errors.push(format!(
                "{id}: owner-ratified status `{status}` requires non-empty `reference`"
            ));
        }

        let enforcement = match parse_str_array(&mut f, "enforcement", &id) {
            Ok(v) => v,
            Err(e) => {
                errors.push(e);
                Vec::new()
            }
        };
        let beads = match parse_str_array(&mut f, "beads", &id) {
            Ok(v) => v,
            Err(e) => {
                errors.push(e);
                Vec::new()
            }
        };
        if let Err(e) = f.finish() {
            errors.push(format!("{id}: {e}"));
        }

        rows.push(DecisionRow {
            id,
            doc,
            status,
            owner_ratified,
            open_question,
            superseded_by,
            date,
            reference,
            enforcement,
            beads,
        });
    }

    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(rows)
}

/// Parses level-2 (`## Heading`) sections of an ADR Markdown document.
fn parse_adr_sections(markdown: &str) -> BTreeMap<String, String> {
    let mut sections: BTreeMap<String, String> = BTreeMap::new();
    let mut current_heading: Option<String> = None;
    let mut body_lines: Vec<&str> = Vec::new();

    for line in markdown.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            if let Some(prev) = current_heading.take() {
                sections.insert(prev, body_lines.join("\n").trim().to_owned());
                body_lines.clear();
            }
            current_heading = Some(rest.trim().to_owned());
        } else if current_heading.is_some() {
            body_lines.push(line);
        }
    }
    if let Some(prev) = current_heading {
        sections.insert(prev, body_lines.join("\n").trim().to_owned());
    }
    sections
}

/// Extracts the leading status token from the `## Status` section body.
fn extract_adr_status(sections: &BTreeMap<String, String>) -> Option<String> {
    let body = sections.get("Status")?;
    let first_non_empty = body.lines().map(str::trim).find(|line| !line.is_empty())?;
    let cleaned = first_non_empty.trim_matches('`').trim_matches('*').trim();
    if cleaned.starts_with("superseded by") {
        return Some("superseded by".to_owned());
    }
    cleaned.split_whitespace().next().map(|tok| {
        tok.trim_matches('`')
            .trim_matches('*')
            .trim_end_matches(&['.', ',', ';', ':'][..])
            .to_owned()
    })
}

fn check_adr_file_completeness(
    adr_id: &str,
    doc_path: &str,
    markdown: &str,
) -> Result<BTreeMap<String, String>, Vec<String>> {
    let sections = parse_adr_sections(markdown);
    let mut errors = Vec::new();
    for &heading in REQUIRED_ADR_HEADINGS {
        match sections.get(heading) {
            None => errors.push(format!(
                "{adr_id} ({doc_path}): missing required heading `## {heading}`"
            )),
            Some(body) if body.trim().is_empty() => errors.push(format!(
                "{adr_id} ({doc_path}): required heading `## {heading}` has empty body"
            )),
            Some(_) => {}
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(sections)
}

fn check_adr_status_mirror(
    row: &DecisionRow,
    sections: &BTreeMap<String, String>,
) -> Result<(), String> {
    let file_status = extract_adr_status(sections).ok_or_else(|| {
        format!(
            "{} ({}): missing status value under `## Status`",
            row.id, row.doc
        )
    })?;
    if !VALID_STATUSES.contains(&file_status.as_str()) {
        return Err(format!(
            "{} ({}): invalid file status `{file_status}`",
            row.id, row.doc
        ));
    }
    if file_status != row.status {
        return Err(format!(
            "{} ({}): ADR file Status `{file_status}` differs from registries/decisions.toml status `{}`",
            row.id, row.doc, row.status
        ));
    }
    Ok(())
}

fn load_gate_sets(root: &Path) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    let bytes = fs::read(root.join("registries/gates.toml"))
        .map_err(|e| format!("read registries/gates.toml: {e}"))?;
    let reg = parse_register_bytes(&bytes, "registries/gates.toml")
        .map_err(|errs| format!("parse registries/gates.toml: {errs:?}"))?;
    let mut all_gates = BTreeSet::new();
    let mut kill_gates = BTreeSet::new();
    for g in &reg.gates {
        all_gates.insert(g.id.clone());
        if g.is_kill() {
            kill_gates.insert(g.id.clone());
        }
    }
    Ok((all_gates, kill_gates))
}

fn load_refusal_codes(root: &Path) -> Result<BTreeSet<String>, String> {
    let bytes = fs::read(root.join("registries/refusals.toml"))
        .map_err(|e| format!("read registries/refusals.toml: {e}"))?;
    let tbl = toml::parse(&bytes).map_err(|e| format!("parse registries/refusals.toml: {e}"))?;
    let mut codes = BTreeSet::new();
    if let Some(Value::Array(arr)) = tbl.get("refusal") {
        for item in arr {
            if let Value::Table(row) = &item.value
                && let Some(Value::Str(s)) = row.get("code")
            {
                codes.insert(s.clone());
            }
        }
    }
    Ok(codes)
}

fn load_invariant_ids(root: &Path) -> Result<BTreeSet<String>, String> {
    let bytes = fs::read(root.join("registries/invariants.toml"))
        .map_err(|e| format!("read registries/invariants.toml: {e}"))?;
    let tbl = toml::parse(&bytes).map_err(|e| format!("parse registries/invariants.toml: {e}"))?;
    let mut ids = BTreeSet::new();
    for key in ["invariant", "obligation", "proof_obligation"] {
        if let Some(Value::Array(arr)) = tbl.get(key) {
            for item in arr {
                if let Value::Table(row) = &item.value
                    && let Some(Value::Str(s)) = row.get("id")
                {
                    ids.insert(s.clone());
                }
            }
        }
    }
    Ok(ids)
}

fn is_well_formed_spark_inv_or_po(id: &str) -> bool {
    let suffix = id
        .strip_prefix("INV-SPARK-")
        .or_else(|| id.strip_prefix("PO-SPARK-"));
    matches!(
        suffix,
        Some(digits) if digits.len() == 2 && digits.bytes().all(|b| b.is_ascii_digit())
    )
}

fn check_enforcement_identifiers(
    rows: &[DecisionRow],
    all_gates: &BTreeSet<String>,
    refusals: &BTreeSet<String>,
    invariants: &BTreeSet<String>,
    require_spark_invariants_live: bool,
) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    for row in rows {
        for eid in &row.enforcement {
            if eid.starts_with("GATE-") || eid.starts_with("KILL-") || eid.starts_with("INT-") {
                if !all_gates.contains(eid) {
                    errors.push(format!(
                        "{}: enforcement gate `{eid}` does not exist in registries/gates.toml",
                        row.id
                    ));
                }
            } else if eid.starts_with("FROB-REF-") {
                if !refusals.contains(eid) {
                    errors.push(format!(
                        "{}: enforcement refusal `{eid}` does not exist in registries/refusals.toml",
                        row.id
                    ));
                }
            } else if eid.starts_with("INV-SPARK-") || eid.starts_with("PO-SPARK-") {
                if !is_well_formed_spark_inv_or_po(eid) {
                    errors.push(format!(
                        "{}: malformed Spark invariant/PO identifier `{eid}`",
                        row.id
                    ));
                } else if require_spark_invariants_live && !invariants.contains(eid) {
                    errors.push(format!(
                        "{}: enforcement invariant/PO `{eid}` does not exist in registries/invariants.toml",
                        row.id
                    ));
                }
            } else {
                errors.push(format!(
                    "{}: unrecognized enforcement identifier `{eid}` (expected GATE-*, KILL-*, INT-*, FROB-REF-*, INV-SPARK-*, or PO-SPARK-*)",
                    row.id
                ));
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(())
}

fn parse_mechanisms_table(markdown: &str) -> Result<Vec<MechanismRow>, String> {
    let mut rows = Vec::new();
    let mut in_table = false;
    let mut saw_separator = false;

    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("| Mechanism |") {
            in_table = true;
            saw_separator = false;
            continue;
        }
        if !in_table {
            continue;
        }
        if !trimmed.starts_with('|') {
            if saw_separator {
                break;
            }
            continue;
        }
        if !saw_separator && trimmed.contains("---") {
            saw_separator = true;
            continue;
        }
        let cells: Vec<String> = trimmed
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_owned())
            .collect();
        if cells.len() != 4 {
            return Err(format!(
                "MECHANISMS.md row `{trimmed}`: expected 4 columns, got {}",
                cells.len()
            ));
        }
        rows.push(MechanismRow {
            mechanism: cells[0].clone(),
            tier: cells[1].clone(),
            kill_gate: cells[2].clone(),
            beads_cell: cells[3].clone(),
        });
    }

    if rows.is_empty() {
        return Err("MECHANISMS.md: no mechanism rows parsed".to_owned());
    }
    Ok(rows)
}

fn extract_bead_keys(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for raw in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        if raw.len() < 4 {
            continue;
        }
        let is_bead = (raw.starts_with("BD-")
            || raw.starts_with("FD-")
            || (raw.starts_with('N') && raw.contains('-')))
            && raw.bytes().any(|b| b.is_ascii_digit());
        if is_bead {
            out.insert(raw.to_owned());
        }
    }
    out
}

fn has_pilot_bead(beads_cell: &str) -> bool {
    let lower = beads_cell.to_ascii_lowercase();
    (lower.contains("(pilot)") || lower.contains("(pilots)") || lower.contains("pilot)"))
        && !extract_bead_keys(beads_cell).is_empty()
}

fn validate_mechanism_rows(
    rows: &[MechanismRow],
    kill_gates: &BTreeSet<String>,
) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    if rows.len() != 19 {
        errors.push(format!(
            "MECHANISMS.md: expected 19 mechanism rows, found {}",
            rows.len()
        ));
    }

    for row in rows {
        let is_frontier = row.tier.contains("[F]");
        let is_moonshot = row.tier.contains("[M]");
        let is_reserved = row.tier.to_ascii_lowercase().contains("reserved");
        let is_hypothesis = row.tier == "HYPOTHESIS";

        if is_frontier || (is_moonshot && !is_reserved) {
            let kg = row.kill_gate.trim_matches('`').trim();
            if !kg.starts_with("KILL-") || !kill_gates.contains(kg) {
                errors.push(format!(
                    "mechanism `{}` ({}): must name a registered kill gate in registries/gates.toml, got `{}`",
                    row.mechanism, row.tier, row.kill_gate
                ));
            }
            if !has_pilot_bead(&row.beads_cell) {
                errors.push(format!(
                    "mechanism `{}` ({}): must name a pilot bead, got `{}`",
                    row.mechanism, row.tier, row.beads_cell
                ));
            }
        } else if is_moonshot && is_reserved {
            if !has_pilot_bead(&row.beads_cell) {
                errors.push(format!(
                    "reserved mechanism `{}`: must name its pilot bead, got `{}`",
                    row.mechanism, row.beads_cell
                ));
            }
            let lower_kg = row.kill_gate.to_ascii_lowercase();
            if !lower_kg.contains("reserved") || !lower_kg.contains("no kill gate") {
                errors.push(format!(
                    "reserved mechanism `{}`: must state why it has no kill gate, got `{}`",
                    row.mechanism, row.kill_gate
                ));
            }
        } else if is_hypothesis {
            let kg = row.kill_gate.trim_matches('`').trim();
            if !kg.starts_with("KILL-") || !kill_gates.contains(kg) {
                errors.push(format!(
                    "HYPOTHESIS mechanism `{}`: must name a registered kill gate, got `{}`",
                    row.mechanism, row.kill_gate
                ));
            }
        }
    }

    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(())
}

fn check_verbs_against_toml(
    expected_verbs: &[(&str, &str)],
    verbs_toml_bytes: &[u8],
) -> Result<(), Vec<String>> {
    let root = toml::parse(verbs_toml_bytes).map_err(|e| vec![format!("parse verbs.toml: {e}")])?;
    let mut found: BTreeMap<String, Option<String>> = BTreeMap::new();
    if let Some(Value::Array(arr)) = root.get("verb") {
        for item in arr {
            if let Value::Table(row) = &item.value
                && let Some(Value::Str(name)) = row.get("name")
            {
                let ms = row.get("milestone").and_then(|v| match v {
                    Value::Str(s) => Some(s.clone()),
                    _ => None,
                });
                found.insert(name.clone(), ms);
            }
        }
    }

    let mut errors = Vec::new();
    for &(verb, expected_ms) in expected_verbs {
        match found.get(verb) {
            None => errors.push(format!(
                "verb `{verb}` ({expected_ms}) missing from verbs.toml"
            )),
            Some(Some(actual_ms)) if actual_ms != expected_ms => errors.push(format!(
                "verb `{verb}`: expected milestone `{expected_ms}`, got `{actual_ms}`"
            )),
            Some(_) => {}
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(())
}

#[test]
fn adr_files_complete() {
    let root = repo_root();
    let raw = fs::read(root.join(DECISIONS_TOML_PATH)).expect("read registries/decisions.toml");
    let rows = parse_decisions_toml(&raw).expect("registries/decisions.toml must parse cleanly");

    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(
        ids, EXPECTED_ADR_IDS,
        "registries/decisions.toml must list ADR-SPARK-01 through ADR-SPARK-10 in order"
    );

    // Hand-authored schema exists and is valid non-empty JSON.
    let schema_text =
        read_text(&root.join(DECISIONS_SCHEMA_PATH)).expect("read decisions.schema.json");
    assert!(
        schema_text.contains("\"frob.decisions/1\""),
        "decisions.schema.json must pin frob.decisions/1"
    );

    for row in &rows {
        let md = read_text(&root.join(&row.doc)).expect("ADR file must exist");
        let sections = check_adr_file_completeness(&row.id, &row.doc, &md)
            .expect("ADR file must carry all seven non-empty headings");

        if row.id == "ADR-SPARK-01" {
            assert_eq!(
                row.status, "unratified",
                "ADR-SPARK-01 must start unratified"
            );
            assert!(
                row.owner_ratified,
                "ADR-SPARK-01 must be marked owner_ratified = true"
            );
            assert_eq!(row.open_question.as_deref(), Some("OPEN-SPARK-1"));
            let decision = sections.get("Decision").expect("Decision section");
            assert!(
                decision.contains("50%") && decision.contains("15%"),
                "ADR-SPARK-01 must record FrankenSim's 50% / 15% optimization-funding falsifier"
            );
        } else {
            assert_eq!(
                row.status, "accepted",
                "{} must start with status `accepted`",
                row.id
            );
        }
    }
}

#[test]
fn adr_enforcement_resolves() {
    let root = repo_root();
    let raw = fs::read(root.join(DECISIONS_TOML_PATH)).expect("read registries/decisions.toml");
    let rows = parse_decisions_toml(&raw).expect("parse registries/decisions.toml");

    let (all_gates, _kill_gates) = load_gate_sets(&root).expect("load registries/gates.toml");
    let refusals = load_refusal_codes(&root).expect("load registries/refusals.toml");
    let invariants = load_invariant_ids(&root).expect("load registries/invariants.toml");

    // Round-4 review note #1: N21c-27 (INV-SPARK-01..10, PO-SPARK-01..04) is not a dependency
    // of N21a-03. Enforce live invariant presence automatically as soon as Spark rows land in
    // registries/invariants.toml, while always enforcing live gate & refusal resolution now.
    let spark_invariants_present = invariants
        .iter()
        .any(|id| id.starts_with("INV-SPARK-") || id.starts_with("PO-SPARK-"));

    check_enforcement_identifiers(
        &rows,
        &all_gates,
        &refusals,
        &invariants,
        spark_invariants_present,
    )
    .expect("every enforcement identifier in registries/decisions.toml must resolve");

    // Also verify the live invariant checker on synthetic populated & dangling fixtures.
    let mut full_invs = invariants.clone();
    for id in [
        "INV-SPARK-01",
        "INV-SPARK-02",
        "INV-SPARK-03",
        "INV-SPARK-05",
        "INV-SPARK-06",
        "INV-SPARK-07",
        "INV-SPARK-09",
        "INV-SPARK-10",
        "PO-SPARK-01",
        "PO-SPARK-02",
        "PO-SPARK-03",
    ] {
        full_invs.insert(id.to_owned());
    }
    check_enforcement_identifiers(&rows, &all_gates, &refusals, &full_invs, true)
        .expect("all Spark invariants/POs resolve once populated by N21c-27");

    full_invs.remove("INV-SPARK-07");
    let errs = check_enforcement_identifiers(&rows, &all_gates, &refusals, &full_invs, true)
        .expect_err("missing INV-SPARK-07 must fail when live invariant enforcement is active");
    assert!(
        errs.iter().any(|e| e.contains("INV-SPARK-07")),
        "error must name INV-SPARK-07: {errs:?}"
    );
}

#[test]
fn tier_register_frontier_rows_have_kill_gates() {
    let root = repo_root();
    let (_all_gates, kill_gates) = load_gate_sets(&root).expect("load registries/gates.toml");
    let md = read_text(&root.join(MECHANISMS_MD_PATH)).expect("read docs/spark/MECHANISMS.md");
    let rows = parse_mechanisms_table(&md).expect("parse MECHANISMS.md table");

    validate_mechanism_rows(&rows, &kill_gates)
        .expect("live docs/spark/MECHANISMS.md must satisfy all tier, kill-gate, and pilot rules");

    // Negative fixture: removing the pilot bead from the Metal [F] row must fail.
    let broken_md = md.replace(
        "| Metal backend as a rollout tier | [F] | KILL-METAL | N21b-04 (pilot), BD-174, BD-217 |",
        "| Metal backend as a rollout tier | [F] | KILL-METAL | BD-174, BD-217 |",
    );
    assert_ne!(broken_md, md, "Metal row fixture replacement must match");
    let broken_rows = parse_mechanisms_table(&broken_md).expect("parse broken fixture");
    let errs = validate_mechanism_rows(&broken_rows, &kill_gates)
        .expect_err("Metal row without pilot bead must fail");
    assert!(
        errs.iter()
            .any(|e| e.contains("Metal backend as a rollout tier") && e.contains("pilot")),
        "failure must name Metal row and missing pilot: {errs:?}"
    );
}

#[test]
fn tier_register_matches_decisions() {
    let root = repo_root();
    let raw = fs::read(root.join(DECISIONS_TOML_PATH)).expect("read registries/decisions.toml");
    let decisions = parse_decisions_toml(&raw).expect("parse registries/decisions.toml");
    let md = read_text(&root.join(MECHANISMS_MD_PATH)).expect("read docs/spark/MECHANISMS.md");
    let mechanisms = parse_mechanisms_table(&md).expect("parse MECHANISMS.md");

    let all_mech_beads: BTreeSet<String> = mechanisms
        .iter()
        .flat_map(|m| extract_bead_keys(&m.beads_cell))
        .collect();

    for dec in &decisions {
        let matched: Vec<&str> = dec
            .beads
            .iter()
            .map(String::as_str)
            .filter(|b| all_mech_beads.contains(*b))
            .collect();
        assert!(
            !matched.is_empty(),
            "{}: none of its governed beads {:?} appear in docs/spark/MECHANISMS.md",
            dec.id,
            dec.beads
        );
    }
}

#[test]
fn adr_status_mirrors_row() {
    let root = repo_root();
    let raw = fs::read(root.join(DECISIONS_TOML_PATH)).expect("read registries/decisions.toml");
    let decisions = parse_decisions_toml(&raw).expect("parse registries/decisions.toml");

    for row in &decisions {
        let md = read_text(&root.join(&row.doc)).expect("read ADR file");
        let sections = parse_adr_sections(&md);
        check_adr_status_mirror(row, &sections)
            .expect("ADR file Status must equal registries/decisions.toml row status");
    }

    // Negative fixture: ADR-SPARK-01 file at `unratified`, row changed to `ratified`.
    let mut drifted = decisions[0].clone();
    assert_eq!(drifted.id, "ADR-SPARK-01");
    drifted.status = "ratified".to_owned();
    let adr01_md = read_text(&root.join(&drifted.doc)).expect("read ADR-SPARK-01.md");
    let adr01_sections = parse_adr_sections(&adr01_md);
    let err = check_adr_status_mirror(&drifted, &adr01_sections)
        .expect_err("ADR-SPARK-01 file `unratified` vs row `ratified` must fail");
    assert!(
        err.contains("ADR-SPARK-01") && err.contains("unratified") && err.contains("ratified"),
        "drift error must name ADR-SPARK-01 and both statuses: {err}"
    );
}

#[test]
fn adr_missing_heading_fails() {
    let root = repo_root();
    let md = read_text(&root.join("docs/adr/ADR-SPARK-03.md")).expect("read ADR-SPARK-03.md");
    let without_enforcement = md.replace("## Enforcement", "## Removed-Enforcement");
    assert_ne!(without_enforcement, md);

    let errs = check_adr_file_completeness(
        "ADR-SPARK-03",
        "docs/adr/ADR-SPARK-03.md",
        &without_enforcement,
    )
    .expect_err("deleting the Enforcement heading must fail");
    assert!(
        errs.iter()
            .any(|e| e.contains("ADR-SPARK-03") && e.contains("Enforcement")),
        "failure must name ADR-SPARK-03 and Enforcement: {errs:?}"
    );
}

#[test]
fn adr_dangling_enforcement_fails() {
    let root = repo_root();
    let raw = fs::read(root.join(DECISIONS_TOML_PATH)).expect("read registries/decisions.toml");
    let mut rows = parse_decisions_toml(&raw).expect("parse registries/decisions.toml");
    let (all_gates, _) = load_gate_sets(&root).expect("load gates");
    let refusals = load_refusal_codes(&root).expect("load refusals");
    let invariants = load_invariant_ids(&root).expect("load invariants");

    rows[4].enforcement.push("GATE-SPARK-999".to_owned());
    let errs = check_enforcement_identifiers(&rows, &all_gates, &refusals, &invariants, false)
        .expect_err("dangling enforcement gate GATE-SPARK-999 must fail");
    assert!(
        errs.iter()
            .any(|e| e.contains("ADR-SPARK-05") && e.contains("GATE-SPARK-999")),
        "failure must name ADR-SPARK-05 and GATE-SPARK-999: {errs:?}"
    );
}

#[test]
fn frontier_without_kill_gate_fails() {
    let root = repo_root();
    let (_, kill_gates) = load_gate_sets(&root).expect("load gates");
    let md = read_text(&root.join(MECHANISMS_MD_PATH)).expect("read MECHANISMS.md");
    let broken_md = md.replace(
        "| Metal backend as a rollout tier | [F] | KILL-METAL |",
        "| Metal backend as a rollout tier | [F] | — |",
    );
    assert_ne!(broken_md, md);
    let broken_rows = parse_mechanisms_table(&broken_md).expect("parse broken MECHANISMS.md");
    let errs = validate_mechanism_rows(&broken_rows, &kill_gates)
        .expect_err("Frontier row without kill gate must fail");
    assert!(
        errs.iter()
            .any(|e| e.contains("Metal backend as a rollout tier") && e.contains("kill gate")),
        "failure must name Metal row and missing kill gate: {errs:?}"
    );
}

#[test]
fn spark_verbs_listed_exist() {
    let root = repo_root();
    let readme = read_text(&root.join(SPARK_README_PATH)).expect("read docs/spark/README.md");
    let (all_gates, _) = load_gate_sets(&root).expect("load registries/gates.toml");

    // Ownership table completeness in docs/spark/README.md.
    for &crate_name in EXPECTED_SPARK_CRATES {
        assert!(
            readme.contains(crate_name),
            "docs/spark/README.md must list crate/annex `{crate_name}`"
        );
    }
    for &record in EXPECTED_SPARK_RECORDS {
        assert!(
            readme.contains(record),
            "docs/spark/README.md must list record schema `{record}`"
        );
    }
    for &adm in EXPECTED_SPARK_ADMISSION_GATES {
        assert!(
            readme.contains(adm),
            "docs/spark/README.md must list admission gate `{adm}`"
        );
        assert!(
            all_gates.contains(adm),
            "admission gate `{adm}` must exist in registries/gates.toml"
        );
    }
    for &(verb, milestone) in EXPECTED_SPARK_VERBS {
        let needle = format!("| `{verb}` |");
        let line = readme
            .lines()
            .find(|l| l.starts_with(&needle))
            .unwrap_or_else(|| {
                panic!("docs/spark/README.md verb schedule missing row for `{verb}`")
            });
        assert!(
            line.contains(&format!("| {milestone} |")),
            "docs/spark/README.md row for `{verb}` must declare milestone `{milestone}`: {line}"
        );
    }

    // Round-4 review note #1: VERBS-spark is not a dependency of N21a-03; cross-check live
    // registries/verbs.toml automatically once any Spark/Fleet verb lands there (and in N21a-25),
    // while verifying the verb-resolution checker right now on positive and negative fixtures.
    let live_verbs_bytes =
        fs::read(root.join("registries/verbs.toml")).expect("read registries/verbs.toml");
    let live_verbs_str = String::from_utf8_lossy(&live_verbs_bytes);
    if live_verbs_str.contains("name = \"spark.") || live_verbs_str.contains("name = \"fleet.") {
        check_verbs_against_toml(EXPECTED_SPARK_VERBS, &live_verbs_bytes)
            .expect("all nine Spark/Fleet verbs must match milestones in registries/verbs.toml");
    }

    let mut fixture = String::from("schema = \"frob.verbs/1\"\n");
    for &(verb, ms) in EXPECTED_SPARK_VERBS {
        fixture.push_str(&format!(
            "\n[[verb]]\nname = \"{verb}\"\nmilestone = \"{ms}\"\nstatus = \"planned\"\n"
        ));
    }
    check_verbs_against_toml(EXPECTED_SPARK_VERBS, fixture.as_bytes())
        .expect("complete 9-verb fixture must pass");

    let missing_fleet = fixture.replace("name = \"fleet.plan\"", "name = \"fleet.other\"");
    let errs = check_verbs_against_toml(EXPECTED_SPARK_VERBS, missing_fleet.as_bytes())
        .expect_err("missing fleet.plan must fail");
    assert!(
        errs.iter().any(|e| e.contains("fleet.plan")),
        "error must name fleet.plan: {errs:?}"
    );
}

#[test]
fn m2_kill_decision_adr_append_compatible() {
    let root = repo_root();
    let template = read_text(&root.join(KILL_TEMPLATE_PATH))
        .expect("docs/adr/TEMPLATE-KILL-DECISION.md must exist");
    for required in [
        "ADR-<GATE-NAME>-<MILESTONE>",
        "Recording session",
        "Measured Values and Receipts",
        "Outcome",
        "Beads Re-Read",
    ] {
        assert!(
            template.contains(required),
            "kill decision template missing `{required}`"
        );
    }

    // Verify M2 kill decisions (KILL-KIR, KILL-METAL, KILL-BUCKET, KILL-D1) can be appended as
    // `docs/adr/ADR-<gate>-M2.md` using the same seven-heading ADR format + N40-03 fields.
    let (_, kill_gates) = load_gate_sets(&root).expect("load gates");
    for gate in ["KILL-KIR", "KILL-METAL", "KILL-BUCKET", "KILL-D1"] {
        assert!(
            kill_gates.contains(gate),
            "M2 kill gate `{gate}` must be registered in registries/gates.toml"
        );
        let adr_id = format!("ADR-{gate}-M2");
        let adr_path = format!("docs/adr/{adr_id}.md");
        let sample = format!(
            "# {adr_id}: Kill-Gate Decision for `{gate}`\n\n\
             ## Status\n\n\
             accepted\n\n\
             ## Decision\n\n\
             Outcome: not-fired; capability name retained; recording session: FreshM2Review.\n\n\
             ## Reason\n\n\
             Measured values and receipts cleared the trigger bound.\n\n\
             ## Alternatives rejected\n\n\
             Firing fallback recorded verbatim in registries/gates.toml.\n\n\
             ## Enforcement\n\n\
             - `{gate}`\n\n\
             ## Governed beads\n\n\
             - `BD-224` (M2 exit review)\n\n\
             ## Revisit when\n\n\
             Rolling re-read at M3 or subsequent milestone exit.\n"
        );
        let sections = check_adr_file_completeness(&adr_id, &adr_path, &sample)
            .expect("M2 kill decision ADR must satisfy the seven-heading ADR contract");
        let row = DecisionRow {
            id: adr_id.clone(),
            doc: adr_path,
            status: "accepted".to_owned(),
            owner_ratified: false,
            open_question: None,
            superseded_by: None,
            date: Some("2027-01-15".to_owned()),
            reference: Some("BD-224".to_owned()),
            enforcement: vec![gate.to_owned()],
            beads: vec!["BD-224".to_owned()],
        };
        check_adr_status_mirror(&row, &sections)
            .expect("appended M2 kill decision ADR must mirror its registry row");
    }
}

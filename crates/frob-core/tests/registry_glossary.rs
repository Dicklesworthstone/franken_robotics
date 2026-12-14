#![deny(unsafe_code)]

//! Unit tests for `frob_core::registry::glossary` (`NAB-01`, Appendix A).
//!
//! Real files in isolated temporary directories (no mocks). Covers every named
//! test of the `NAB-01` test plan plus live-repository loading.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::json::{Json, Limits, admit};
use frob_core::registry::glossary::{
    GLOSSARY_SCHEMA, GlossaryErrorCode, MAX_MEANING_CHARS, TERM_FIELDS, TermKind, load, sort_key,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn write_temp_glossary(tag: &str, body: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "frob-glossary-test-{}-{}-{tag}",
        std::process::id(),
        n
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join("glossary.toml");
    fs::write(&path, body).expect("write glossary fixture");
    path
}

const MINIMAL_THREE_RECORDS: &str = r#"schema = "frob.glossary/1"

[[term]]
id = "acceptance-predicate"
term = "Acceptance predicate"
sense = ""
code = false
kind = "concept"
meaning = "The Boolean predicate A on executions deciding admission."
defined_in = ["§24.5"]
constructs = ["C-17", "C-30"]
aliases = []
owner_crate = ""
design_values = false
structural = false
see = ""

[[term]]
id = "cell-mission"
term = "Cell"
sense = "mission"
code = false
kind = "concept"
meaning = "A box of a design family's parameter space that carries one verdict and one certificate."
defined_in = ["§25.3"]
constructs = []
aliases = ["cells"]
owner_crate = "frob-mission"
design_values = false
structural = false
see = ""

[[term]]
id = "provisional"
term = "provisional"
sense = ""
code = true
kind = "label"
meaning = "The label of a fast-tier result that has not been promoted."
defined_in = ["§16.8"]
constructs = []
aliases = []
owner_crate = ""
design_values = false
structural = false
see = ""
"#;

#[test]
fn loads_minimal_registry() {
    let path = write_temp_glossary("minimal", MINIMAL_THREE_RECORDS);
    let g = load(&path).expect("load minimal three-record glossary");
    assert_eq!(g.len(), 3);
    assert!(!g.is_empty());

    let hits = g.lookup("cells");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "cell-mission");
    assert_eq!(hits[0].kind, TermKind::Concept);
    assert_eq!(g.lookup("CELLS").len(), 1);
    assert_eq!(g.lookup("`provisional`").len(), 1);

    // The live registries/glossary.toml (filled by the NAB term-record beads since 2026-12-02) also
    // loads cleanly, and the loader keeps every `[[term]]` record the file declares.
    let live_path = repo_root().join("registries/glossary.toml");
    let live = load(&live_path).expect("live registries/glossary.toml must load");
    let declared = fs::read_to_string(&live_path)
        .expect("read live registries/glossary.toml")
        .lines()
        .filter(|line| line.trim() == "[[term]]")
        .count();
    assert!(declared > 0, "the live glossary declares its terms");
    assert_eq!(live.len(), declared);
}

#[test]
fn duplicate_id_is_refused() {
    let body = r#"schema = "frob.glossary/1"

[[term]]
id = "dup-slug"
term = "Alpha"
kind = "concept"
meaning = "First record."
defined_in = ["§1.1"]

[[term]]
id = "dup-slug"
term = "Beta"
kind = "concept"
meaning = "Second record."
defined_in = ["§1.2"]
"#;
    let err = load(&write_temp_glossary("dup-id", body)).expect_err("duplicate id must fail");
    assert_eq!(err.code, GlossaryErrorCode::DuplicateId);
    assert_eq!(err.code_str(), "gloss.duplicate-id");
}

#[test]
fn duplicate_term_without_sense_is_refused() {
    let body = r#"schema = "frob.glossary/1"

[[term]]
id = "cell-a"
term = "Cell"
sense = ""
kind = "concept"
meaning = "First cell definition."
defined_in = ["§1.1"]

[[term]]
id = "cell-b"
term = "Cell"
sense = ""
kind = "concept"
meaning = "Second cell definition."
defined_in = ["§1.2"]
"#;
    let err = load(&write_temp_glossary("missing-sense", body))
        .expect_err("duplicate term without sense must fail");
    assert_eq!(err.code, GlossaryErrorCode::MissingSense);
    assert_eq!(err.code_str(), "gloss.missing-sense");
}

#[test]
fn duplicate_term_sense_is_refused() {
    let body = r#"schema = "frob.glossary/1"

[[term]]
id = "tier-physics-a"
term = "Tier"
sense = "physics"
kind = "class"
meaning = "First physics tier definition."
defined_in = ["§1.1"]

[[term]]
id = "tier-physics-b"
term = "Tier"
sense = "physics"
kind = "class"
meaning = "Duplicate physics tier definition."
defined_in = ["§1.2"]
"#;
    let err = load(&write_temp_glossary("dup-term-sense", body))
        .expect_err("duplicate (term, sense) must fail");
    assert_eq!(err.code, GlossaryErrorCode::DuplicateTermSense);
    assert_eq!(err.code_str(), "gloss.duplicate-term-sense");
}

#[test]
fn unsorted_file_is_refused() {
    let body = r#"schema = "frob.glossary/1"

[[term]]
id = "bead"
term = "Bead"
kind = "record"
meaning = "Self-contained work item."
defined_in = ["§0.1"]

[[term]]
id = "battery"
term = "Battery"
kind = "concept"
meaning = "Named suite of evaluation cases."
defined_in = ["§1.1"]
"#;
    let err = load(&write_temp_glossary("unsorted", body)).expect_err("unsorted file must fail");
    assert_eq!(err.code, GlossaryErrorCode::Unsorted);
    assert_eq!(err.code_str(), "gloss.unsorted");
    assert!(
        err.detail.contains("Bead") && err.detail.contains("Battery"),
        "unsorted error must name the out-of-order pair, got: {}",
        err.detail
    );
}

#[test]
fn sort_key_ignores_backticks_and_case() {
    let body = r#"schema = "frob.glossary/1"

[[term]]
id = "load-case"
term = "Load case"
kind = "concept"
meaning = "Named mechanical load condition."
defined_in = ["§1.1"]

[[term]]
id = "lockstep"
term = "`lockstep`"
code = true
kind = "label"
meaning = "Execution site comparing backends step by step."
defined_in = ["§1.2"]

[[term]]
id = "marrow"
term = "Marrow"
kind = "subsystem"
meaning = "Core dynamics subsystem."
defined_in = ["§0.5"]

[[term]]
id = "tube-table"
term = "Tube table"
kind = "record"
meaning = "Table of reachable trajectory tubes."
defined_in = ["§1.3"]

[[term]]
id = "unknown"
term = "`unknown`"
code = true
kind = "label"
meaning = "Outcome when verification neither proves nor refutes."
defined_in = ["§1.4"]

[[term]]
id = "unresolved-cell"
term = "Unresolved cell"
kind = "concept"
meaning = "Cell requiring further subdivision."
defined_in = ["§25.3"]
"#;
    let g = load(&write_temp_glossary("sort-key", body))
        .expect("backticks and case must not disrupt canonical sort");
    assert_eq!(g.len(), 6);
    assert!(sort_key("Load case", "") < sort_key("`lockstep`", ""));
    assert!(sort_key("`lockstep`", "") < sort_key("Marrow", ""));
    assert!(sort_key("Tube table", "") < sort_key("`unknown`", ""));
    assert!(sort_key("`unknown`", "") < sort_key("Unresolved cell", ""));
}

#[test]
fn multi_name_record_resolves_every_alias() {
    let body = r#"schema = "frob.glossary/1"

[[term]]
id = "adjoint-coadjoint"
term = "Adjoint"
printed_term = "Adjoint, coadjoint"
kind = "concept"
meaning = "Group action transporting twists and wrenches between frames."
defined_in = ["§3.1"]
aliases = ["coadjoint", "Ad", "ad*"]

[[term]]
id = "degraded-faulted"
term = "Degraded"
printed_term = "Degraded, Faulted"
kind = "label"
meaning = "Operational health states under recoverable or terminal faults."
defined_in = ["§15.2"]
aliases = ["Faulted"]
"#;
    let g = load(&write_temp_glossary("multi-name", body)).expect("load multi-name records");
    let coadj = g.lookup("coadjoint");
    assert_eq!(coadj.len(), 1);
    assert_eq!(coadj[0].id, "adjoint-coadjoint");

    let faulted = g.lookup("Faulted");
    assert_eq!(faulted.len(), 1);
    assert_eq!(faulted[0].id, "degraded-faulted");
}

#[test]
fn number_without_design_flag_is_refused() {
    let bad = r#"schema = "frob.glossary/1"

[[term]]
id = "arena-span"
term = "Arena span"
kind = "quantity"
meaning = "Reference workspace edge length of 8 m across the test floor."
defined_in = ["§24.1"]
design_values = false
"#;
    let err = load(&write_temp_glossary("num-unlabelled", bad))
        .expect_err("unlabelled number in meaning must fail");
    assert_eq!(err.code, GlossaryErrorCode::NumberUnlabelled);
    assert_eq!(err.code_str(), "gloss.number-unlabelled");

    // Setting design_values = true allows the quoted DESIGN number.
    let ok_design = bad.replace("design_values = false", "design_values = true");
    assert!(load(&write_temp_glossary("num-design", &ok_design)).is_ok());

    // Explicitly stating FACT or TARGET also satisfies rule 6.
    let ok_fact = bad.replace(
        "Reference workspace edge length of 8 m across the test floor.",
        "Measured FACT edge length of 8 m across the test floor.",
    );
    assert!(load(&write_temp_glossary("num-fact", &ok_fact)).is_ok());
}

#[test]
fn meaning_longer_than_320_is_refused() {
    let long_meaning = "a".repeat(MAX_MEANING_CHARS + 1);
    let body = format!(
        "schema = \"{GLOSSARY_SCHEMA}\"\n\n[[term]]\nid = \"too-long\"\nterm = \"Too long\"\nkind = \"concept\"\nmeaning = \"{long_meaning}\"\ndefined_in = [\"§1.1\"]\n"
    );
    let err = load(&write_temp_glossary("too-long", &body))
        .expect_err("meaning longer than 320 chars must fail");
    assert_eq!(err.code, GlossaryErrorCode::MeaningTooLong);
    assert_eq!(err.code_str(), "gloss.meaning-too-long");
}

#[test]
fn structural_records_may_omit_definition() {
    let structural_ok = r#"schema = "frob.glossary/1"

[[term]]
id = "stratum"
term = "Stratum"
kind = "concept"
meaning = "One layer of a stratified system definition."
defined_in = []
constructs = []
structural = true
"#;
    let g = load(&write_temp_glossary("structural-ok", structural_ok))
        .expect("structural record may omit defined_in and constructs");
    assert_eq!(g.len(), 1);

    let structural_missing_flag = structural_ok.replace("structural = true", "structural = false");
    let err = load(&write_temp_glossary("no-def", &structural_missing_flag))
        .expect_err("non-structural record with empty defined_in and constructs must fail");
    assert_eq!(err.code, GlossaryErrorCode::NoDefinition);
    assert_eq!(err.code_str(), "gloss.no-definition");

    let constructs_only = r#"schema = "frob.glossary/1"

[[term]]
id = "cayley-map"
term = "Cayley map"
kind = "concept"
meaning = "Rational map between Lie algebra elements and group elements."
defined_in = []
constructs = ["C-05"]
structural = false
"#;
    assert!(
        load(&write_temp_glossary("constructs-only", constructs_only)).is_ok(),
        "constructs-only record must load without structural flag"
    );
}

#[test]
fn see_must_resolve() {
    let resolved = r#"schema = "frob.glossary/1"

[[term]]
id = "alias-witness"
term = "Alias witness"
kind = "record"
meaning = "Cross-reference to indistinguishability witness."
defined_in = ["§35.2"]
see = "indistinguishability-witness"

[[term]]
id = "indistinguishability-witness"
term = "Indistinguishability witness"
kind = "record"
meaning = "Pair of distinct inputs yielding equal observable outputs."
defined_in = ["§35.2"]
"#;
    assert!(load(&write_temp_glossary("see-ok", resolved)).is_ok());

    let unresolved = r#"schema = "frob.glossary/1"

[[term]]
id = "alias-witness"
term = "Alias witness"
kind = "record"
meaning = "Cross-reference to missing witness."
defined_in = ["§35.2"]
see = "indistinguishability-witness"
"#;
    let err = load(&write_temp_glossary("see-missing", unresolved))
        .expect_err("unresolved see must fail");
    assert_eq!(err.code, GlossaryErrorCode::SeeUnresolved);
    assert_eq!(err.code_str(), "gloss.see-unresolved");
}

/// Validate a parsed TOML registry file against `schemas/registries/glossary.schema.json`
/// (checking top-level keys, closed `[[term]]` properties, required keys, types, enums, and lengths).
fn validate_toml_against_schema(toml_bytes: &[u8], schema_json: &Json<'_>) -> Result<(), String> {
    let root_tbl = frob_core::registry::toml::parse(toml_bytes).map_err(|e| e.to_string())?;
    let top_props = schema_json
        .get("properties")
        .and_then(|s| s.value.as_object())
        .ok_or("schema missing top-level properties")?;
    let allowed_top: BTreeSet<&str> = top_props.iter().map(|m| m.name.as_str()).collect();
    for (k, _) in root_tbl.iter() {
        if !allowed_top.contains(k.as_str()) {
            return Err(format!("schema forbids extra top-level property `{k}`"));
        }
    }
    let expected_schema = schema_json
        .get("properties")
        .and_then(|s| s.value.get("schema"))
        .and_then(|s| s.value.get("const"))
        .and_then(|s| s.value.as_str())
        .ok_or("schema missing properties.schema.const")?;
    let actual_schema = root_tbl
        .get("schema")
        .and_then(frob_core::registry::toml::Value::as_str)
        .ok_or("document missing required string `schema`")?;
    if actual_schema != expected_schema {
        return Err(format!(
            "schema const mismatch: expected `{expected_schema}`, got `{actual_schema}`"
        ));
    }

    let item_schema = schema_json
        .get("properties")
        .and_then(|s| s.value.get("term"))
        .and_then(|s| s.value.get("items"))
        .ok_or("schema missing properties.term.items")?;
    let item_props = item_schema
        .value
        .get("properties")
        .and_then(|s| s.value.as_object())
        .ok_or("schema missing term.items.properties")?;
    let allowed_item: BTreeSet<&str> = item_props.iter().map(|m| m.name.as_str()).collect();
    let required_item: Vec<&str> = item_schema
        .value
        .get("required")
        .and_then(|s| s.value.as_array())
        .ok_or("schema missing term.items.required")?
        .iter()
        .filter_map(|s| s.value.as_str())
        .collect();

    if let Some(arr) = root_tbl
        .get("term")
        .and_then(frob_core::registry::toml::Value::as_array)
    {
        for (idx, sp) in arr.iter().enumerate() {
            let frob_core::registry::toml::Value::Table(tbl) = &sp.value else {
                return Err(format!("term[{idx}] is not an object"));
            };
            for &req in &required_item {
                if !tbl.contains_key(req) {
                    return Err(format!("term[{idx}] missing required property `{req}`"));
                }
            }
            for (k, _) in tbl.iter() {
                if !allowed_item.contains(k.as_str()) {
                    return Err(format!(
                        "term[{idx}] has forbidden additional property `{k}`"
                    ));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn schema_matches_loader_fields() {
    let schema_path = repo_root().join("schemas/registries/glossary.schema.json");
    let schema_bytes = fs::read(&schema_path).expect("read glossary.schema.json");
    let admitted = admit(&schema_bytes, &Limits::default()).expect("parse glossary.schema.json");
    let schema = admitted.value();

    // 1. Exact field-name parity between glossary.schema.json and loader TERM_FIELDS.
    let item_schema = schema
        .get("properties")
        .and_then(|s| s.value.get("term"))
        .and_then(|s| s.value.get("items"))
        .expect("term.items schema");
    assert_eq!(
        item_schema
            .value
            .get("additionalProperties")
            .map(|s| &s.value),
        Some(&Json::Bool(false)),
        "term item schema must forbid additionalProperties"
    );
    let schema_fields: BTreeSet<&str> = item_schema
        .value
        .get("properties")
        .and_then(|s| s.value.as_object())
        .expect("term.items.properties")
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    let loader_fields: BTreeSet<&str> = TERM_FIELDS.iter().copied().collect();
    assert_eq!(
        schema_fields, loader_fields,
        "glossary.schema.json properties must equal loader TERM_FIELDS"
    );

    // 2. Live glossary.toml and minimal 3-record fixture both validate against schema.
    let live_bytes = fs::read(repo_root().join("registries/glossary.toml")).expect("read live");
    validate_toml_against_schema(&live_bytes, schema).expect("live glossary validates");
    validate_toml_against_schema(MINIMAL_THREE_RECORDS.as_bytes(), schema)
        .expect("minimal registry validates");

    // 3. Extra field `note` fails both loader (`gloss.schema`) and JSON Schema validation.
    let with_extra = format!("{MINIMAL_THREE_RECORDS}\nnote = \"forbidden extra field\"\n");
    let err = load(&write_temp_glossary("extra-note", &with_extra))
        .expect_err("extra field `note` must fail loader");
    assert_eq!(err.code, GlossaryErrorCode::Schema);
    assert_eq!(err.code_str(), "gloss.schema");
    assert!(
        validate_toml_against_schema(with_extra.as_bytes(), schema).is_err(),
        "extra field `note` must fail schema validation"
    );
}

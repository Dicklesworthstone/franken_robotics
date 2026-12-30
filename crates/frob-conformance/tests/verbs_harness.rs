#![deny(unsafe_code)]

//! Unit tests for `NJL-02` (`frob-surface-diff`): independent registry reader, inverse MCP
//! name map, surface parity, closed accepted-differences list, two-level E2E coverage and
//! `LATE_ROWS` self-check, independent NJL-01 derivation parity (`expectation_equals_derivation`),
//! example identity substitution, canonical help-schema snapshot classification, and
//! `INV-TETHER-02` single-envelope enforcement.
//!
//! Run as `cargo test -p frob-conformance --test verbs_harness`.
//! Never deletes files or directories (AGENTS.md Rule 6).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::e2e::json::{JsonValue, obj};
use frob_conformance::e2e::report::ScriptHeader;
use frob_conformance::verbs::{
    COMPAT_TOOL_NAME, DECLARED_DIFFERENCES, DiffClass, EXEMPTIONS, ExampleIdentityError,
    IdentityAgreement, IdentityRow, LATE_ROWS, LateRow, RegistryDoc, VerbKind, VerbRow, VerbTier,
    build_inverse_name_map, check_identities_agree_with_appendix_l, classify_accepted_diff,
    coverage::{LevelStatus, LoggedVerbCall, evaluate_coverage},
    expect::{
        ExpectedAnnotations, ExpectedKeyRule, expect_registered_verb, expect_verb,
        expected_common_properties, expected_refusals, input_schema_contains_int53,
    },
    load_identities, load_registry,
    mcp_client::{McpCallOutcome, McpToolInfo},
    parity::{
        BehaviouralProbe, CliSurfaceSnapshot, CliVerbHelp, McpSurfaceSnapshot, compare_surfaces,
        example_probe_argv, load_raw_input_schemas, parse_single_envelope_stream,
        record_accepted_diff,
    },
    parse_identities_toml, parse_registry, resolve_mcp_tool,
    snapshot::{
        SnapshotChange, apply_snapshot_update, canonical_snapshot_bytes, classify_snapshot_change,
    },
    substitute_example_identities, verb_to_mcp_tool,
};
use frob_core::registry::refusals::{EMBEDDED_REFUSALS_TOML, RefusalRegistry};
use frob_verbs::registry::{VERBS, lookup_input_schema};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn scratch_dir(tag: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "frob_verbs_harness_{tag}_{}_{}",
        std::process::id(),
        seq
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn refusals_reg() -> RefusalRegistry {
    RefusalRegistry::from_bytes(EMBEDDED_REFUSALS_TOML.as_bytes()).expect("parse embedded refusals")
}

fn synth_row(name: &str, cluster: &str, kind: VerbKind, milestone: &str) -> VerbRow {
    VerbRow {
        name: name.to_owned(),
        cluster: cluster.to_owned(),
        kind,
        tier: VerbTier::S,
        capabilities: vec![format!("{cluster}:read")],
        input_schema: format!("frob.{name}.in/1"),
        output_schema: format!("frob.{name}.out/1"),
        refusals: vec![],
        idempotent: kind == VerbKind::Read,
        cost_model: "static: synthetic test row".to_owned(),
        first_milestone: milestone.to_owned(),
        task_clusters: vec![cluster.to_owned()],
        examples: vec![format!("frob {} --json", name.replace('.', " "))],
        purpose: format!("Synthetic verb {name}."),
        use_when: "Synthetic test only.".to_owned(),
        owner: "frob-verbs".to_owned(),
        public: false,
        paginated: false,
        estimable: false,
        destructive: kind == VerbKind::Admin,
        key_optional: false,
        exports: false,
        released: false,
        schema_version: 1,
        wait: None,
        actions: vec![],
        params: BTreeMap::new(),
        needs_groups: vec![],
        loop_override: false,
        from_proposal: false,
        machine: false,
        machine_refusals: vec![],
        engines: vec![],
        engine_refusals: vec![],
        memo: false,
        reports: false,
        artifact_reader: false,
    }
}

fn doc_from_rows(rows: Vec<VerbRow>) -> RegistryDoc {
    RegistryDoc {
        schema: "frob.verbs/1".into(),
        rows,
        declared_tasks: BTreeSet::new(),
        retired_names: BTreeSet::new(),
        admission_checks: vec![],
        digest_hex: "0".repeat(64),
    }
}

fn build_matching_cli_and_mcp(
    doc: &RegistryDoc,
    refusals: &RefusalRegistry,
    raw_schemas: &BTreeMap<String, String>,
) -> (CliSurfaceSnapshot, McpSurfaceSnapshot) {
    let mut cli = CliSurfaceSnapshot::default();
    let mut tools = Vec::new();
    for row in &doc.rows {
        cli.listed_verbs.insert(row.name.clone());
        cli.linked_by_verb.insert(row.name.clone(), true);
        let raw = raw_schemas
            .get(&row.name)
            .map(String::as_str)
            .unwrap_or("{}");
        let exp = expect_registered_verb(row, raw, refusals, doc);
        let mut props = Vec::new();
        for cp in &exp.common_properties {
            let mut fields = vec![("type", JsonValue::String("string".into()))];
            if let Some(kr) = cp.key_rule {
                fields.push(("x-frob-key", JsonValue::String(kr.as_str().into())));
            }
            props.push((cp.name.to_owned(), obj(fields)));
        }
        let in_schema = obj(vec![
            ("type", JsonValue::String("object".into())),
            ("properties", JsonValue::Object(props)),
        ]);
        let out_schema = obj(vec![(
            "$id",
            JsonValue::String(format!("frob.envelope/1;verb={}", row.name)),
        )]);
        cli.help_by_verb.insert(
            row.name.clone(),
            CliVerbHelp {
                verb: row.name.clone(),
                entry_name: row.name.clone(),
                input_schema: in_schema.clone(),
                output_schema: out_schema.clone(),
                refusals: exp.refusals.clone(),
                examples: row.examples.clone(),
            },
        );
        let codes_csv: Vec<String> = exp.refusals.iter().map(u16::to_string).collect();
        tools.push(McpToolInfo {
            name: verb_to_mcp_tool(&row.name),
            description: format!(
                "{} {} Cost: static. Refusals (FROB-REF-): {}.",
                row.purpose,
                row.use_when,
                codes_csv.join(", ")
            ),
            input_schema: in_schema,
            output_schema: Some(out_schema),
            tags: exp.tags,
            annotations: Some(exp.annotations),
            explicit_refusals: Some(exp.refusals),
        });
    }
    let mcp = McpSurfaceSnapshot {
        transports: vec!["stdio".into()],
        tools,
        unknown_tool_probe: None,
    };
    (cli, mcp)
}

#[test]
fn inverse_name_map() {
    let rows = vec![synth_row(
        "telemetry.inspect-pixel",
        "telemetry",
        VerbKind::Read,
        "M2",
    )];
    let inv = build_inverse_name_map(&rows);
    assert_eq!(
        resolve_mcp_tool(&inv, "telemetry_inspect_pixel"),
        Some("telemetry.inspect-pixel")
    );
    assert_eq!(resolve_mcp_tool(&inv, "unmapped_tool_name"), None);

    // Confirm an unmapped MCP tool name lands in `extra_mcp`.
    let doc = doc_from_rows(rows);
    let reg = refusals_reg();
    let raw = BTreeMap::new();
    let (cli, mut mcp) = build_matching_cli_and_mcp(&doc, &reg, &raw);
    mcp.tools.push(McpToolInfo {
        name: "rogue_unmapped_tool".into(),
        description: "Rogue".into(),
        input_schema: obj(vec![]),
        output_schema: None,
        tags: vec![],
        annotations: None,
        explicit_refusals: None,
    });
    let rec = compare_surfaces(
        &doc,
        &reg,
        &raw,
        None,
        "M2",
        "in-process",
        &cli,
        Some(&mcp),
        &[],
    );
    assert_eq!(rec.extra_mcp, vec!["rogue_unmapped_tool".to_owned()]);
    assert!(!rec.is_clean());
}

#[test]
fn parity_detects_missing_and_extra() {
    let rows = vec![
        synth_row("alpha.one", "alpha", VerbKind::Read, "M0"),
        synth_row("alpha.two", "alpha", VerbKind::Read, "M0"),
    ];
    let doc = doc_from_rows(rows);
    let reg = refusals_reg();
    let raw = BTreeMap::new();
    let (mut cli, mut mcp) = build_matching_cli_and_mcp(&doc, &reg, &raw);

    // Plant all four set defects: missing_cli, extra_cli, missing_mcp, extra_mcp.
    cli.listed_verbs.remove("alpha.one");
    cli.listed_verbs.insert("alpha.ghost-cli".into());
    mcp.tools.retain(|t| t.name != "alpha_two");
    mcp.tools.push(McpToolInfo {
        name: "alpha_ghost_mcp".into(),
        description: "Planted extra tool".into(),
        input_schema: obj(vec![]),
        output_schema: None,
        tags: vec![],
        annotations: None,
        explicit_refusals: None,
    });

    let rec = compare_surfaces(
        &doc,
        &reg,
        &raw,
        None,
        "M0",
        "in-process",
        &cli,
        Some(&mcp),
        &[],
    );
    assert_eq!(rec.missing_cli, vec!["alpha.one".to_owned()]);
    assert_eq!(rec.extra_cli, vec!["alpha.ghost-cli".to_owned()]);
    assert_eq!(rec.missing_mcp, vec!["alpha.two".to_owned()]);
    assert_eq!(rec.extra_mcp, vec!["alpha_ghost_mcp".to_owned()]);
    assert!(!rec.is_clean());
}

#[test]
fn parity_requires_base_tags_from_outside_the_selected_family() {
    let mut base = synth_row("session.focus", "session", VerbKind::Mutate, "M0");
    base.task_clusters = vec!["base".into()];
    base.key_optional = true;
    let mut read = synth_row("doctor", "operator", VerbKind::Read, "M0");
    read.task_clusters = vec!["orient".into()];
    let mut doc = parse_registry(
        r#"schema = "frob.verbs/1"
[[task_cluster]]
name = "author"
activity = "Make and change a design"
tools = []
"#,
    )
    .unwrap();
    doc.rows = vec![base, read];
    let reg = refusals_reg();
    let raw = BTreeMap::new();
    let (cli, mut mcp) = build_matching_cli_and_mcp(&doc, &reg, &raw);
    let compare = |surface: &McpSurfaceSnapshot| {
        compare_surfaces(
            &doc,
            &reg,
            &raw,
            Some("session"),
            "M0",
            "in-process",
            &cli,
            Some(surface),
            &[],
        )
    };
    assert!(
        compare(&mcp)
            .field_diffs
            .iter()
            .all(|diff| diff.field != "tags")
    );
    let focus = mcp
        .tools
        .iter_mut()
        .find(|t| t.name == "session_focus")
        .unwrap();
    assert!(focus.tags.iter().any(|tag| tag == "task:base"));
    assert!(focus.tags.iter().any(|tag| tag == "task:orient"));
    assert!(focus.tags.iter().any(|tag| tag == "task:author"));
    focus.tags.retain(|tag| tag != "task:orient");
    let broken = compare(&mcp);
    assert!(broken.field_diffs.iter().any(|diff| {
        diff.verb == "session.focus"
            && diff.field == "tags"
            && diff.registry.contains("task:orient")
    }));
}

#[test]
fn parity_field_diff_refusals() {
    let mut row = synth_row("design.check", "design", VerbKind::Read, "M1");
    row.refusals = vec![101, 104];
    let doc = doc_from_rows(vec![row]);
    let reg = refusals_reg();
    let raw = BTreeMap::new();
    let (mut cli, mut mcp) = build_matching_cli_and_mcp(&doc, &reg, &raw);

    // Plant refusal omission on CLI (drops 104) AND in MCP description (drops 104).
    cli.help_by_verb
        .get_mut("design.check")
        .expect("cli help")
        .refusals
        .retain(|&c| c != 104);
    mcp.tools[0].description = "Run check. Refusals (FROB-REF-): 101, 720, 723, 724, 802.".into();

    let rec = compare_surfaces(
        &doc,
        &reg,
        &raw,
        None,
        "M1",
        "in-process",
        &cli,
        Some(&mcp),
        &[],
    );
    assert!(
        rec.field_diffs
            .iter()
            .any(|d| d.verb == "design.check" && d.field == "refusals")
    );
    assert!(
        rec.field_diffs
            .iter()
            .any(|d| d.verb == "design.check" && d.field == "description.refusals")
    );

    // Also verify a `run` tool served without `sync_wait_ms` produces a `field_diffs` entry (AC3).
    let run_doc = doc_from_rows(vec![synth_row("sim.run", "sim", VerbKind::Run, "M0")]);
    let (run_cli, mut run_mcp) = build_matching_cli_and_mcp(&run_doc, &reg, &raw);
    if let JsonValue::Object(ref mut members) = run_mcp.tools[0].input_schema {
        for (k, v) in members.iter_mut() {
            if k == "properties"
                && let JsonValue::Object(props) = v
            {
                props.retain(|(pk, _)| pk != "sync_wait_ms");
            }
        }
    }
    let run_rec = compare_surfaces(
        &run_doc,
        &reg,
        &raw,
        None,
        "M0",
        "in-process",
        &run_cli,
        Some(&run_mcp),
        &[],
    );
    assert!(
        run_rec
            .field_diffs
            .iter()
            .any(|d| d.field == "mcp.input_schema.properties.sync_wait_ms")
    );
}

#[test]
fn exemptions_closed() {
    assert_eq!(EXEMPTIONS.len(), 1);
    assert_eq!(EXEMPTIONS[0].name, "unknown-verb");
    assert_eq!(DECLARED_DIFFERENCES.len(), 3);

    // Unknown difference name must fail closed.
    assert!(classify_accepted_diff("made-up-exemption").is_err());

    let mut ex = BTreeSet::new();
    let mut decl = BTreeSet::new();
    assert_eq!(
        record_accepted_diff("unknown-verb", &mut ex, &mut decl).expect("unknown-verb"),
        DiffClass::Exemption
    );
    for name in ["wait-default", "verb-invoke", "session-focus-mcp"] {
        assert_eq!(
            record_accepted_diff(name, &mut ex, &mut decl).expect(name),
            DiffClass::DeclaredDifference
        );
    }
    // `exemptions_used` can hold NOTHING but `"unknown-verb"`.
    assert_eq!(
        ex.into_iter().collect::<Vec<_>>(),
        vec!["unknown-verb".to_owned()]
    );
    assert_eq!(decl.len(), 3);

    // Verify `verb_invoke` on MCP records `verb-invoke` in `declared_differences_used` and
    // unknown-verb probe records `unknown-verb` ONLY in `exemptions_used`.
    let doc = doc_from_rows(vec![
        synth_row("sim.run", "sim", VerbKind::Run, "M0"),
        synth_row("session.focus", "session", VerbKind::Mutate, "M0"),
    ]);
    let reg = refusals_reg();
    let raw = BTreeMap::new();
    let (mut cli, mut mcp) = build_matching_cli_and_mcp(&doc, &reg, &raw);
    cli.unknown_verb_probe = Some((3, Some("FROB-REF-801".into())));
    mcp.unknown_tool_probe = Some(McpCallOutcome::JsonRpcError {
        code: -32602,
        message: "Unknown tool: __probe__".into(),
    });
    mcp.tools.push(McpToolInfo {
        name: COMPAT_TOOL_NAME.into(),
        description: "Compatibility wrapper".into(),
        input_schema: obj(vec![]),
        output_schema: None,
        tags: vec![],
        annotations: None,
        explicit_refusals: None,
    });

    let rec = compare_surfaces(
        &doc,
        &reg,
        &raw,
        None,
        "M0",
        "in-process",
        &cli,
        Some(&mcp),
        &[],
    );
    assert!(rec.is_clean(), "unexpected diffs: {rec:?}");
    assert_eq!(rec.exemptions_used, vec!["unknown-verb".to_owned()]);
    assert_eq!(
        rec.declared_differences_used,
        vec![
            "session-focus-mcp".to_owned(),
            "verb-invoke".to_owned(),
            "wait-default".to_owned()
        ]
    );
}

#[test]
fn coverage_two_levels() {
    let doc = doc_from_rows(vec![synth_row(
        "design.check",
        "design",
        VerbKind::Read,
        "M1",
    )]);
    let scripts = vec![ScriptHeader {
        script: "verbs_design".into(),
        path: PathBuf::from("scripts/e2e/verbs_design.sh"),
        bead: "VERBS-design".into(),
        milestone: "M1".into(),
        labels: vec!["verb:design.check".into()],
        gates: vec!["GATE-TETHER-02".into()],
        seed: 1,
        timeout_s: 600,
        needs: vec!["cpu".into()],
        plants: vec![],
    }];
    let calls = vec![LoggedVerbCall {
        script: "verbs_design".into(),
        verb: "design.check".into(),
        ok: true,
        exit: 0,
        refusal_code: None,
        expected_refusal: false,
    }];
    let rec = evaluate_coverage(&doc, None, "M1", &BTreeSet::new(), &scripts, &calls, &[])
        .expect("coverage");
    assert_eq!(rec.verbs[0].surface, LevelStatus::Covered);
    assert_eq!(rec.verbs[0].capability, LevelStatus::Missing);
    assert!(rec.verbs_without_surface.is_empty());
    assert_eq!(
        rec.verbs_without_capability,
        vec!["design.check".to_owned()]
    );
    assert!(!rec.is_clean());
}

#[test]
fn coverage_early_form() {
    let doc = doc_from_rows(vec![synth_row("synth.early", "synth", VerbKind::Run, "M4")]);
    let mut implemented = BTreeSet::new();
    implemented.insert("synth.early".to_owned());
    let scripts = vec![ScriptHeader {
        script: "verbs_synth".into(),
        path: PathBuf::from("scripts/e2e/verbs_synth.sh"),
        bead: "VERBS-synth".into(),
        milestone: "M3".into(),
        labels: vec!["verb:synth.early".into()],
        gates: vec![],
        seed: 1,
        timeout_s: 600,
        needs: vec![],
        plants: vec![],
    }];
    let calls = vec![LoggedVerbCall {
        script: "verbs_synth".into(),
        verb: "synth.early".into(),
        ok: true,
        exit: 0,
        refusal_code: None,
        expected_refusal: false,
    }];
    let rec =
        evaluate_coverage(&doc, None, "M3", &implemented, &scripts, &calls, &[]).expect("coverage");
    assert_eq!(rec.verbs[0].surface, LevelStatus::Covered);
    assert_eq!(rec.verbs[0].capability, LevelStatus::Missing);
}

#[test]
fn coverage_late_row() {
    let doc = doc_from_rows(vec![synth_row("synth.late", "synth", VerbKind::Run, "M1")]);
    let late = [LateRow {
        verb: "synth.late",
        first_milestone: "M1",
        lands: "M2",
        bead: "BD-LATE",
        reason: "synthetic late row test",
    }];
    let scripts = vec![ScriptHeader {
        script: "verbs_synth".into(),
        path: PathBuf::from("scripts/e2e/verbs_synth.sh"),
        bead: "VERBS-synth".into(),
        milestone: "M1".into(),
        labels: vec!["verb:synth.late".into()],
        gates: vec![],
        seed: 1,
        timeout_s: 600,
        needs: vec![],
        plants: vec![],
    }];
    let calls = vec![LoggedVerbCall {
        script: "verbs_synth".into(),
        verb: "synth.late".into(),
        ok: false,
        exit: 5,
        refusal_code: Some("FROB-REF-724".into()),
        expected_refusal: true,
    }];

    // At M1 with LATE_ROWS entry: satisfied as `late-724`.
    let rec_m1 =
        evaluate_coverage(&doc, None, "M1", &BTreeSet::new(), &scripts, &calls, &late).expect("m1");
    assert_eq!(
        rec_m1.verbs[0].capability,
        LevelStatus::Late724 {
            bead: "BD-LATE".into()
        }
    );
    assert!(rec_m1.is_clean());

    // At M2 (`lands`): ordinary rule applies -> missing!
    let rec_m2 =
        evaluate_coverage(&doc, None, "M2", &BTreeSet::new(), &scripts, &calls, &late).expect("m2");
    assert_eq!(rec_m2.verbs[0].capability, LevelStatus::Missing);
    assert!(!rec_m2.is_clean());

    // Without LATE_ROWS declaration at M1: missing!
    let rec_undeclared =
        evaluate_coverage(&doc, None, "M1", &BTreeSet::new(), &scripts, &calls, &[])
            .expect("undeclared");
    assert_eq!(rec_undeclared.verbs[0].capability, LevelStatus::Missing);
}

#[test]
fn late_rows_closed() {
    assert_eq!(LATE_ROWS.len(), 13);
    let committed = load_registry(&repo_root().join("registries/verbs.toml"))
        .expect("load committed registries/verbs.toml");
    // Shipped 13 entries pass self-check against committed M0 registry.
    frob_conformance::verbs::validate_late_rows(LATE_ROWS, &committed.rows, "M0", &BTreeSet::new())
        .expect("shipped LATE_ROWS valid against committed registry");

    // Unregistered verb fails self-check.
    let unregistered = [LateRow {
        verb: "ghost.nonexistent",
        first_milestone: "M0",
        lands: "M1",
        bead: "BD-000",
        reason: "planted unregistered",
    }];
    assert!(
        frob_conformance::verbs::validate_late_rows(
            &unregistered,
            &committed.rows,
            "M0",
            &BTreeSet::new()
        )
        .is_err()
    );

    // Entry whose `lands` equals `first_milestone` fails self-check.
    let same_m = [LateRow {
        verb: "session.open",
        first_milestone: "M0",
        lands: "M0",
        bead: "BD-138",
        reason: "planted same milestone",
    }];
    assert!(
        frob_conformance::verbs::validate_late_rows(
            &same_m,
            &committed.rows,
            "M0",
            &BTreeSet::new()
        )
        .is_err()
    );

    // Planted stale entry for `scene.import` implemented at M3 fails at `lands = M5`.
    let scene_doc = doc_from_rows(vec![synth_row(
        "scene.import",
        "scene",
        VerbKind::Mutate,
        "M3",
    )]);
    let stale = [LateRow {
        verb: "scene.import",
        first_milestone: "M3",
        lands: "M5",
        bead: "BD-398",
        reason: "planted stale entry",
    }];
    let mut impl_set = BTreeSet::new();
    impl_set.insert("scene.import".to_owned());
    let errs =
        frob_conformance::verbs::validate_late_rows(&stale, &scene_doc.rows, "M5", &impl_set)
            .expect_err("stale entry must fail");
    assert!(errs.iter().any(|e| e.contains("stale")));
}

#[test]
fn expectation_equals_derivation() {
    let root = repo_root();
    let doc = load_registry(&root.join("registries/verbs.toml")).expect("parse verbs.toml");
    let reg = refusals_reg();
    assert_eq!(doc.rows.len(), VERBS.len(), "reader and VERBS count match");

    for entry in &VERBS {
        let row = doc.find(entry.name).unwrap_or_else(|| {
            panic!("independent reader missing committed verb `{}`", entry.name)
        });
        let raw_in = lookup_input_schema(entry.name).unwrap_or("{}");
        let exp_props = expected_common_properties(row, &[]);
        let der_props = entry.common_properties();

        let exp_summary: Vec<(&str, &str, Option<&str>)> = exp_props
            .iter()
            .map(|p| (p.name, p.cli_flag, p.key_rule.map(ExpectedKeyRule::as_str)))
            .collect();
        let der_summary: Vec<(&str, &str, Option<&str>)> = der_props
            .iter()
            .map(|p| (p.name, p.cli_flag, p.key_rule.map(|k| k.as_str())))
            .collect();
        assert_eq!(
            exp_summary, der_summary,
            "common_properties mismatch on `{}`",
            entry.name
        );

        let exp_refs = expected_refusals(row, raw_in, &reg, &[]);
        let der_refs: Vec<u16> = entry
            .all_refusals_with(raw_in, &reg)
            .into_iter()
            .map(|r| r.code)
            .collect();
        assert_eq!(
            exp_refs, der_refs,
            "all_refusals mismatch on `{}`",
            entry.name
        );

        let exp = expect_registered_verb(row, raw_in, &reg, &doc);
        assert_eq!(exp.tags, entry.tags(), "tags mismatch on `{}`", entry.name);
        let ann = entry.annotations();
        assert_eq!(
            exp.annotations,
            ExpectedAnnotations {
                read_only: ann.read_only,
                idempotent: ann.idempotent,
                destructive: ann.destructive,
                open_world_hint: ann.open_world_hint,
            },
            "annotations mismatch on `{}`",
            entry.name
        );
    }

    // Synthetic nested int53 input expects 808; string-only read row does not.
    let nested_int_schema = r#"{"type":"object","properties":{"cfg":{"type":"object","properties":{"steps":{"type":"integer"}}}}}"#;
    let string_only_schema = r#"{"type":"object","properties":{"label":{"type":"string"}}}"#;
    assert!(input_schema_contains_int53(nested_int_schema));
    assert!(!input_schema_contains_int53(string_only_schema));
    let read_row = synth_row("synth.read", "synth", VerbKind::Read, "M0");
    assert!(expected_refusals(&read_row, nested_int_schema, &reg, &[]).contains(&808));
    assert!(!expected_refusals(&read_row, string_only_schema, &reg, &[]).contains(&808));

    // `idempotency_key` placed in `required` array triggers `field_diffs`.
    let mut_doc = doc_from_rows(vec![synth_row(
        "design.edit",
        "design",
        VerbKind::Mutate,
        "M1",
    )]);
    let raw_map = BTreeMap::new();
    let (mut cli, mcp) = build_matching_cli_and_mcp(&mut_doc, &reg, &raw_map);
    if let JsonValue::Object(ref mut members) = cli
        .help_by_verb
        .get_mut("design.edit")
        .unwrap()
        .input_schema
    {
        members.push((
            "required".into(),
            JsonValue::Array(vec![JsonValue::String("idempotency_key".into())]),
        ));
    }
    let rec = compare_surfaces(
        &mut_doc,
        &reg,
        &raw_map,
        None,
        "M1",
        "in-process",
        &cli,
        Some(&mcp),
        &[],
    );
    assert!(
        rec.field_diffs
            .iter()
            .any(|d| d.field == "cli.input_schema.required")
    );
}

#[test]
fn independence_source_scan() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = [
        crate_dir.join("src/verbs/mod.rs"),
        crate_dir.join("src/verbs/expect.rs"),
        crate_dir.join("src/verbs/mcp_client.rs"),
        crate_dir.join("src/verbs/parity.rs"),
        crate_dir.join("src/verbs/coverage.rs"),
        crate_dir.join("src/verbs/snapshot.rs"),
        crate_dir.join("src/bin/frob-surface-diff.rs"),
    ];
    for p in &files {
        let src = fs::read_to_string(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
        let code: String = src
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !code.contains("frob_verbs"),
            "{} must not import `frob_verbs` (NJL-02 AC10 independence)",
            p.display()
        );
    }
}

#[test]
fn missing_key_skipped_before_admission() {
    let doc = doc_from_rows(vec![synth_row(
        "design.edit",
        "design",
        VerbKind::Mutate,
        "M1",
    )]);
    let reg = refusals_reg();
    let raw = BTreeMap::new();
    let (cli, mcp) = build_matching_cli_and_mcp(&doc, &reg, &raw);
    let probes = vec![BehaviouralProbe {
        verb: "design.edit".into(),
        cli_missing_key: Some((0, None)),
        ..BehaviouralProbe::default()
    }];

    // M0: skipped naming `N32a-09`, NOT in `behaviour_diffs`.
    let rec_m0 = compare_surfaces(
        &doc,
        &reg,
        &raw,
        None,
        "M0",
        "in-process",
        &cli,
        Some(&mcp),
        &probes,
    );
    assert!(rec_m0.behaviour_diffs.is_empty());
    assert!(
        rec_m0
            .skipped_checks
            .iter()
            .any(|s| s.verb == "design.edit" && s.reason == "N32a-09")
    );

    // M1: keyless `design.edit` succeeding is a `behaviour_diffs` entry!
    let rec_m1 = compare_surfaces(
        &doc,
        &reg,
        &raw,
        None,
        "M1",
        "in-process",
        &cli,
        Some(&mcp),
        &probes,
    );
    assert!(
        rec_m1
            .behaviour_diffs
            .iter()
            .any(|d| d.verb == "design.edit" && d.check == "missing-idempotency-key")
    );
}

#[test]
fn spot_checks_follow_fields() {
    let edit = synth_row("design.edit", "design", VerbKind::Mutate, "M1");
    let mut focus = synth_row("session.focus", "session", VerbKind::Mutate, "M0");
    focus.key_optional = true;
    let mut plan = synth_row("study.plan", "study", VerbKind::Run, "M2");
    plan.key_optional = true;
    let mut pag_read = synth_row("capabilities", "operator", VerbKind::Read, "M0");
    pag_read.paginated = true;
    let mut bank = synth_row("scene.bank", "scene", VerbKind::Read, "M3");
    bank.actions.push(frob_conformance::verbs::ActionSpec {
        name: "add".into(),
        kind: VerbKind::Mutate,
        capabilities: vec!["scene:write".into()],
        paginated: false,
        destructive: false,
    });

    let doc = doc_from_rows(vec![edit, focus, plan, pag_read, bank]);
    let reg = refusals_reg();
    let raw = BTreeMap::new();
    let (cli, mut mcp) = build_matching_cli_and_mcp(&doc, &reg, &raw);

    // Remove `follow` from paginated `read` (`capabilities`) on MCP -> field_diff.
    let cap_tool = mcp
        .tools
        .iter_mut()
        .find(|t| t.name == "capabilities")
        .expect("capabilities tool");
    if let JsonValue::Object(ref mut members) = cap_tool.input_schema {
        for (k, v) in members.iter_mut() {
            if k == "properties"
                && let JsonValue::Object(props) = v
            {
                props.retain(|(pk, _)| pk != "follow");
            }
        }
    }
    // Serve `scene.bank` with `read_only: true` despite Mutate action -> field_diff.
    let bank_tool = mcp
        .tools
        .iter_mut()
        .find(|t| t.name == "scene_bank")
        .expect("scene_bank tool");
    bank_tool.annotations.as_mut().unwrap().read_only = true;

    let probes = vec![
        BehaviouralProbe {
            verb: "design.edit".into(),
            cli_missing_key: Some((3, Some("FROB-REF-805".into()))),
            ..BehaviouralProbe::default()
        },
        BehaviouralProbe {
            verb: "session.focus".into(),
            cli_missing_key: Some((0, None)),
            ..BehaviouralProbe::default()
        },
        BehaviouralProbe {
            verb: "study.plan".into(),
            cli_missing_key: Some((0, None)),
            ..BehaviouralProbe::default()
        },
    ];

    let rec = compare_surfaces(
        &doc,
        &reg,
        &raw,
        None,
        "M2",
        "in-process",
        &cli,
        Some(&mcp),
        &probes,
    );
    assert!(
        rec.behaviour_diffs.is_empty(),
        "key probes should pass: {:?}",
        rec.behaviour_diffs
    );
    assert!(
        rec.field_diffs
            .iter()
            .any(|d| d.verb == "capabilities" && d.field == "mcp.input_schema.properties.follow")
    );
    assert!(
        rec.field_diffs
            .iter()
            .any(|d| d.verb == "scene.bank" && d.field == "annotations")
    );
}

#[test]
fn answers_by_handler_presence() {
    let doc = doc_from_rows(vec![
        synth_row("early.verb", "early", VerbKind::Run, "M4"),
        synth_row("broken.verb", "broken", VerbKind::Run, "M0"),
    ]);
    let reg = refusals_reg();
    let raw = BTreeMap::new();
    let (cli, mcp) = build_matching_cli_and_mcp(&doc, &reg, &raw);
    let probes = vec![
        // Implemented early (M4 row answering at M0): NOT a behaviour_diff.
        BehaviouralProbe {
            verb: "early.verb".into(),
            cli_handler_probe: Some((0, None)),
            ..BehaviouralProbe::default()
        },
        // Listed implemented yet answers FROB-REF-724: MUST be a behaviour_diff!
        BehaviouralProbe {
            verb: "broken.verb".into(),
            cli_handler_probe: Some((5, Some("FROB-REF-724".into()))),
            ..BehaviouralProbe::default()
        },
    ];
    let rec = compare_surfaces(
        &doc,
        &reg,
        &raw,
        None,
        "M0",
        "in-process",
        &cli,
        Some(&mcp),
        &probes,
    );
    assert!(!rec.behaviour_diffs.iter().any(|d| d.verb == "early.verb"));
    assert!(
        rec.behaviour_diffs
            .iter()
            .any(|d| d.verb == "broken.verb" && d.check == "linked-handler-answered-724")
    );
}

#[test]
fn example_identities_substituted() {
    let full_r = format!("r:{}", "19e2".repeat(16));
    let ids = vec![IdentityRow {
        abbrev: "r:19e2".into(),
        full: full_r.clone(),
        kind: "run".into(),
        source: "fixtures/verbs/run".into(),
        milestone: "M1".into(),
    }];
    let res = substitute_example_identities(
        "run.show",
        "frob run show r:19e2 quad-a --compare r:19e2 --json",
        &ids,
        "M1",
        true,
        None,
    )
    .expect("substitute");
    assert_eq!(
        res.resolved,
        format!("frob run show {full_r} quad-a --compare {full_r} --json")
    );
    assert_eq!(res.substitutions.len(), 2);

    // Also confirm committed `fixtures/verbs/identities.toml` parses cleanly.
    let _committed_ids = load_identities(&repo_root().join("fixtures/verbs/identities.toml"))
        .expect("parse committed fixtures/verbs/identities.toml");
}

#[test]
fn example_unresolved() {
    let future_row = vec![IdentityRow {
        abbrev: "r:19e2".into(),
        full: format!("r:{}", "19e2".repeat(16)),
        kind: "run".into(),
        source: "fixtures/verbs/run".into(),
        milestone: "M2".into(),
    }];

    // Absent verb gets well-formed all-zero identity so schema passes and reaches 724.
    let absent = substitute_example_identities(
        "run.show",
        "frob run show r:19e2 --json",
        &future_row,
        "M1",
        false,
        None,
    )
    .expect("absent verb substitution");
    assert_eq!(
        absent.resolved,
        format!("frob run show r:{} --json", "0".repeat(64))
    );

    // Implemented verb with row milestone > build milestone fails as `example-unresolved`.
    let err = substitute_example_identities(
        "run.show",
        "frob run show r:19e2 --json",
        &future_row,
        "M1",
        true,
        None,
    )
    .expect_err("must fail unresolved");
    assert_eq!(
        err,
        ExampleIdentityError::Unresolved {
            verb: "run.show".into(),
            abbrev: "r:19e2".into(),
        }
    );

    // `j:` abbreviation resolves to submitted fresh job ID.
    let job_sub = substitute_example_identities(
        "job.wait",
        "frob job wait j:77c0 --json",
        &[],
        "M1",
        true,
        Some("j:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
    )
    .expect("job substitution");
    assert!(job_sub.resolved.contains("j:aaaa"));
}

#[test]
fn example_identities_agree() {
    let dir = scratch_dir("identities_agree");
    let missing_path = dir.join("IDENTITIES.toml");
    assert_eq!(
        check_identities_agree_with_appendix_l(&[], &missing_path).expect("missing skip"),
        IdentityAgreement::SkippedMissingAppendixL
    );

    let appendix_toml = format!(
        "schema = \"frob.appendix-l.identities/1\"\n\n[[identity]]\nabbrev = \"b3:61f0\"\nfull = \"b3:{}\"\n",
        "61f0".repeat(16)
    );
    fs::write(&missing_path, appendix_toml).expect("write scratch appendix-l");

    let matching = parse_identities_toml(&format!(
        "schema = \"frob.verbs.identities/1\"\n\n[[identity]]\nabbrev = \"b3:61f0\"\nfull = \"b3:{}\"\nkind = \"blob\"\nsource = \"test\"\nmilestone = \"M1\"\n",
        "61f0".repeat(16)
    ))
    .expect("parse matching");
    assert_eq!(
        check_identities_agree_with_appendix_l(&matching, &missing_path).expect("agree"),
        IdentityAgreement::Agreed { shared_count: 1 }
    );

    let conflicting = parse_identities_toml(&format!(
        "schema = \"frob.verbs.identities/1\"\n\n[[identity]]\nabbrev = \"b3:61f0\"\nfull = \"b3:{}\"\nkind = \"blob\"\nsource = \"test\"\nmilestone = \"M1\"\n",
        "dead".repeat(16)
    ))
    .expect("parse conflicting");
    assert!(matches!(
        check_identities_agree_with_appendix_l(&conflicting, &missing_path).expect("disagree"),
        IdentityAgreement::Disagreed(ref diffs) if !diffs.is_empty()
    ));

    // The map of Appendix L writes the abbreviation with its ellipsis, as the specification does.
    let printed = |full: &str| {
        format!(
            "schema = \"frob.golden-identities/1\"\n\n[[identity]]\nabbrev = \"b3:61f0…\"\nfull = \"{full}\"\n"
        )
    };
    fs::write(&missing_path, printed(&format!("b3:{}", "61f0".repeat(16)))).expect("write");
    assert_eq!(
        check_identities_agree_with_appendix_l(&matching, &missing_path).expect("agree"),
        IdentityAgreement::Agreed { shared_count: 1 }
    );
    assert!(matches!(
        check_identities_agree_with_appendix_l(&conflicting, &missing_path).expect("disagree"),
        IdentityAgreement::Disagreed(ref diffs) if diffs.len() == 1
    ));
    // Before it is blessed there is nothing to agree with.
    fs::write(&missing_path, printed("")).expect("write");
    assert_eq!(
        check_identities_agree_with_appendix_l(&matching, &missing_path).expect("agree"),
        IdentityAgreement::Agreed { shared_count: 0 }
    );

    // The two committed maps.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = fs::read_to_string(root.join("fixtures/verbs/identities.toml")).expect("read");
    let committed = parse_identities_toml(&text).expect("the committed map");
    let golden = root.join("fixtures/golden/appendix-l/IDENTITIES.toml");
    let agreement = check_identities_agree_with_appendix_l(&committed, &golden).expect("compare");
    assert!(
        matches!(agreement, IdentityAgreement::Agreed { .. }),
        "{agreement:?}"
    );
}

fn sample_help_result(
    extra_in_prop: Option<(&str, bool)>,
    out_prop_name: &str,
    out_schema_ver: u32,
) -> JsonValue {
    let mut in_props = vec![(
        "model".into(),
        obj(vec![("type", JsonValue::String("string".into()))]),
    )];
    let mut req = vec![JsonValue::String("model".into())];
    if let Some((name, is_req)) = extra_in_prop {
        in_props.push((
            name.into(),
            obj(vec![("type", JsonValue::String("string".into()))]),
        ));
        if is_req {
            req.push(JsonValue::String(name.into()));
        }
    }
    obj(vec![
        (
            "entry",
            obj(vec![
                ("name", JsonValue::String("wm.load".into())),
                ("kind", JsonValue::String("mutate".into())),
                (
                    "input_schema",
                    JsonValue::String("frob.wm.load.in/1".into()),
                ),
                (
                    "output_schema",
                    JsonValue::String(format!("frob.wm.load.out/{out_schema_ver}")),
                ),
            ]),
        ),
        (
            "input_schema",
            obj(vec![
                ("type", JsonValue::String("object".into())),
                ("properties", JsonValue::Object(in_props)),
                ("required", JsonValue::Array(req)),
            ]),
        ),
        (
            "output_schema",
            obj(vec![(
                "$defs",
                obj(vec![(
                    "result",
                    obj(vec![(
                        "properties",
                        JsonValue::Object(vec![(
                            out_prop_name.into(),
                            obj(vec![("type", JsonValue::String("string".into()))]),
                        )]),
                    )]),
                )]),
            )]),
        ),
        (
            "refusals",
            JsonValue::Array(vec![obj(vec![(
                "code",
                JsonValue::String("FROB-REF-511".into()),
            )])]),
        ),
        (
            "examples",
            JsonValue::Array(vec![JsonValue::String("frob wm load ./m --json".into())]),
        ),
    ])
}

#[test]
fn snapshot_classify_additive() {
    let base = sample_help_result(None, "model_weight_id", 1);
    let with_opt = sample_help_result(Some(("from_proposal", false)), "model_weight_id", 1);
    assert!(matches!(
        classify_snapshot_change(&base, &with_opt).expect("classify"),
        SnapshotChange::Additive(_)
    ));
}

#[test]
fn snapshot_classify_breaking() {
    let base = sample_help_result(None, "model_weight_id", 1);
    let renamed = sample_help_result(None, "model_weight_id_renamed", 1);
    assert!(matches!(
        classify_snapshot_change(&base, &renamed).expect("classify renamed"),
        SnapshotChange::Breaking(_)
    ));

    let new_req = sample_help_result(Some(("mandatory_new", true)), "model_weight_id", 1);
    assert!(matches!(
        classify_snapshot_change(&base, &new_req).expect("classify new required"),
        SnapshotChange::Breaking(_)
    ));
}

#[test]
fn snapshot_update_refuses_breaking() {
    let dir = scratch_dir("snapshot_refuse");
    let snap = dir.join("load.help.json");
    let base = sample_help_result(None, "model_weight_id", 1);
    apply_snapshot_update(&snap, &base).expect("initial create");
    let orig_bytes = fs::read(&snap).expect("read initial");

    // Breaking rename at same major version MUST be refused, leaving file untouched.
    let renamed_v1 = sample_help_result(None, "model_weight_id_renamed", 1);
    let err = apply_snapshot_update(&snap, &renamed_v1).expect_err("must refuse breaking v1");
    assert!(err.contains("breaking"));
    assert_eq!(fs::read(&snap).expect("unchanged"), orig_bytes);

    // Raising major version to /2 archives old v1 beside new snapshot and updates cleanly.
    let renamed_v2 = sample_help_result(None, "model_weight_id_renamed", 2);
    apply_snapshot_update(&snap, &renamed_v2).expect("v2 update allowed");
    assert!(dir.join("load.help.v1.json").is_file());
    assert_eq!(fs::read(dir.join("load.help.v1.json")).unwrap(), orig_bytes);
}

#[test]
fn canonical_json_stable() {
    let a = obj(vec![
        ("z", JsonValue::Number("1".into())),
        (
            "a",
            obj(vec![
                ("b", JsonValue::Bool(true)),
                ("a", JsonValue::String("x".into())),
            ]),
        ),
    ]);
    let b = obj(vec![
        (
            "a",
            obj(vec![
                ("a", JsonValue::String("x".into())),
                ("b", JsonValue::Bool(true)),
            ]),
        ),
        ("z", JsonValue::Number("1".into())),
    ]);
    assert_eq!(
        canonical_snapshot_bytes(&a).expect("canon a"),
        canonical_snapshot_bytes(&b).expect("canon b")
    );
}

#[test]
fn one_envelope_per_call() {
    let one = r#"{"schema":"frob.envelope/1","verb":"doctor","ok":true,"exit":0}"#;
    assert!(parse_single_envelope_stream(one).is_ok());

    let with_progress = concat!(
        r#"{"schema":"frob.progress/1","job":"j:1","state":"running","done":1,"total":2,"unit":"ticks"}"#,
        "\n",
        r#"{"schema":"frob.envelope/1","verb":"sim.run","ok":true,"exit":0}"#
    );
    assert!(parse_single_envelope_stream(with_progress).is_ok());

    // Planted two-envelope output MUST fail (INV-TETHER-02).
    let two = format!("{one}\n{one}\n");
    let err = parse_single_envelope_stream(&two).expect_err("two envelopes must fail");
    assert!(err.contains("2 envelopes"));
}

#[test]
fn independent_reader_parses_committed_registry() {
    let text = fs::read_to_string(repo_root().join("registries/verbs.toml")).expect("read");
    let doc = parse_registry(&text).expect("parse");
    assert_eq!(doc.schema, "frob.verbs/1");
    assert_eq!(doc.rows.len(), VERBS.len());
    assert!(doc.retired_names.contains("eval.audit"));
}

#[test]
fn mcp_unknown_tool_probe_is_checked_even_without_cli_unknown_verb_probe() {
    let rows = vec![synth_row("alpha.one", "alpha", VerbKind::Read, "M0")];
    let doc = doc_from_rows(rows);
    let reg = refusals_reg();
    let raw = BTreeMap::new();
    let (cli, mut mcp) = build_matching_cli_and_mcp(&doc, &reg, &raw);
    assert!(cli.unknown_verb_probe.is_none());

    // Wrong JSON-RPC error code on MCP unknown-tool probe must fail closed even when
    // `cli.unknown_verb_probe` was not supplied (e.g. `--no-spot-checks` mode).
    mcp.unknown_tool_probe = Some(McpCallOutcome::JsonRpcError {
        code: -32601,
        message: "Method not found".into(),
    });
    let rec = compare_surfaces(
        &doc,
        &reg,
        &raw,
        None,
        "M0",
        "in-process",
        &cli,
        Some(&mcp),
        &[],
    );
    assert!(!rec.is_clean());
    assert!(
        rec.behaviour_diffs
            .iter()
            .any(|d| d.check == "unknown-verb-mcp"),
        "expected unknown-verb-mcp behaviour diff, got {:?}",
        rec.behaviour_diffs
    );

    // Correct `-32602 Unknown tool` probe passes and records the `unknown-verb` exemption.
    mcp.unknown_tool_probe = Some(McpCallOutcome::JsonRpcError {
        code: -32602,
        message: "Unknown tool: __frob_nonexistent_verb_probe__".into(),
    });
    let ok_rec = compare_surfaces(
        &doc,
        &reg,
        &raw,
        None,
        "M0",
        "in-process",
        &cli,
        Some(&mcp),
        &[],
    );
    assert!(ok_rec.is_clean());
    assert!(ok_rec.exemptions_used.iter().any(|e| e == "unknown-verb"));
}

#[test]
fn raw_input_schemas_load_from_schemas_verbs_and_include_sim_estimate_808() {
    let root = repo_root();
    let doc = load_registry(&root.join("registries/verbs.toml")).expect("load verbs.toml");
    let reg = refusals_reg();
    let raw = load_raw_input_schemas(&root, &doc);

    assert_eq!(
        raw.len(),
        doc.rows.len(),
        "every registered verb must load its raw input schema from schemas/verbs/"
    );
    let est = doc.find("sim.estimate").expect("sim.estimate row");
    let est_raw = raw.get("sim.estimate").expect("sim.estimate raw schema");
    assert!(
        input_schema_contains_int53(est_raw),
        "sim.estimate input schema declares int53 `worlds`"
    );
    let expected = expect_verb(
        est,
        est_raw,
        &reg,
        &doc.admission_checks_for("sim.estimate"),
    );
    assert_eq!(
        expected.refusals,
        vec![720, 723, 724, 802, 808],
        "sim.estimate must expect FROB-REF-808 from its int53 `worlds` parameter"
    );
}

#[test]
fn unlinked_handler_probe_uses_substituted_example_argv() {
    let root = repo_root();
    let doc = load_registry(&root.join("registries/verbs.toml")).expect("load verbs.toml");
    let ids = load_identities(&root.join("fixtures/verbs/identities.toml")).expect("identities");

    let est = doc.find("sim.estimate").expect("sim.estimate row");
    let est_argv = example_probe_argv(est, &ids, "M0", false, false);
    assert_eq!(
        est_argv,
        vec![
            "sim",
            "estimate",
            "quad-a",
            "--scene",
            "terrain:stairs@0.4",
            "--worlds",
            "2048",
            "--seconds",
            "20",
            "--tier",
            "gpu-cuda",
            "--json",
        ]
    );

    let replay = doc.find("sim.replay").expect("sim.replay row");
    let replay_argv = example_probe_argv(replay, &ids, "M0", false, false);
    let zero_run = format!("r:{}", "0".repeat(64));
    assert_eq!(
        replay_argv,
        vec![
            "sim", "replay", "--run", &zero_run, "--world", "311", "--key", "rp-1", "--json",
        ]
    );

    let replay_no_key = example_probe_argv(replay, &ids, "M1", false, true);
    assert_eq!(
        replay_no_key,
        vec![
            "sim", "replay", "--run", &zero_run, "--world", "311", "--json"
        ]
    );
}

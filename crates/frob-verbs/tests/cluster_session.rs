//! `VERBS-session` cluster registry and M0 declaration tests (`GATE-TETHER-02`, `BD-022`).
//!
//! Operates directly against the real generated `VERBS` table, embedded schemas,
//! embedded `RefusalRegistry`, and NJL-01 derivation/shadowing checks (zero mocks).

use std::collections::{BTreeMap, BTreeSet};

use frob_verbs::envelope::{Schema, Tree, embedded_registry};
use frob_verbs::registry::{
    Kind, MAX_TOOLS_PER_TASK_CLUSTER, Milestone, Tier, VERBS, VerbEntry, lookup,
    lookup_input_schema, lookup_schema, lookup_tool, parse_arguments,
};

fn session_rows() -> impl Iterator<Item = &'static VerbEntry> {
    VERBS.iter().filter(|entry| entry.cluster == "session")
}

fn check_session_names(names: &[&str]) -> Result<(), String> {
    const EXPECTED: &[&str] = &[
        "session.close",
        "session.focus",
        "session.open",
        "session.show",
    ];
    if names != EXPECTED {
        return Err(format!(
            "session cluster rows {names:?} != expected {EXPECTED:?}"
        ));
    }
    Ok(())
}

#[test]
fn rows_present() {
    let names: Vec<&str> = session_rows().map(|r| r.name).collect();
    check_session_names(&names).expect("exact 4 session rows present");

    let mut with_extra = names.clone();
    with_extra.push("session.list");
    assert!(check_session_names(&with_extra).is_err());

    let mut with_removed = names;
    with_removed.pop();
    assert!(check_session_names(&with_removed).is_err());
}

#[test]
fn kinds_milestones_tiers() {
    let expected = [
        ("session.close", Kind::Mutate, false, false),
        ("session.focus", Kind::Mutate, true, false),
        ("session.open", Kind::Mutate, false, false),
        ("session.show", Kind::Read, false, true),
    ];
    let rows: Vec<_> = session_rows().collect();
    assert_eq!(rows.len(), expected.len());
    for (row, (name, kind, key_opt, paginated)) in rows.into_iter().zip(expected) {
        assert_eq!(row.name, name);
        assert_eq!(row.kind, kind);
        assert_eq!(row.first_milestone, Milestone::M0);
        assert_eq!(row.tier, Tier::S);
        assert_eq!(row.key_optional, key_opt);
        assert_eq!(row.paginated, paginated);
        assert_eq!(row.idempotent, kind == Kind::Read);
        assert_eq!(row.owner, "frob-verbs");
    }
}

#[test]
fn schemas_and_scopes() {
    for row in session_rows() {
        for (dir, id) in [("in", row.input_schema), ("out", row.output_schema)] {
            assert_eq!(id.as_str(), format!("frob.{}.{dir}/1", row.name));
            let raw = lookup_schema(id.as_str()).expect("schema embedded");
            let doc = Tree::parse(raw.as_bytes()).expect("valid JSON schema");
            let example = &doc
                .get("examples")
                .and_then(Tree::as_array)
                .expect("schema examples")[0];
            Schema::compile(doc.clone())
                .expect("schema compiles")
                .validate(example)
                .expect("schema example validates");
        }
        assert!(row.capabilities.is_empty());
        assert!(row.public);
    }
}

#[test]
fn refusal_lists() {
    let reg = embedded_registry().expect("embedded refusals load");
    for row in session_rows() {
        assert!(
            row.refusals.is_empty(),
            "{} chapter refusals must be empty",
            row.name
        );
        let raw = lookup_input_schema(row.name).unwrap();
        let codes: Vec<u16> = row
            .all_refusals_with(raw, reg)
            .into_iter()
            .map(|r| {
                assert!(
                    r.typed().and_then(|c| reg.row(c)).is_some(),
                    "{}: refusal {} must exist in registries/refusals.toml",
                    row.name,
                    r.code
                );
                r.code
            })
            .collect();
        let expected: &[u16] = match row.name {
            "session.focus" => &[720, 723, 724, 725, 802, 803, 804],
            "session.open" => &[720, 723, 724, 725, 802, 803, 804, 805, 808],
            "session.close" => &[720, 723, 724, 725, 802, 803, 804, 805],
            "session.show" => &[720, 723, 724, 802, 806, 807, 808],
            other => panic!("unexpected session row {other}"),
        };
        assert_eq!(codes, expected, "{} derived refusals mismatch", row.name);
    }
}

#[test]
fn scopes_by_rule() {
    for row in session_rows() {
        assert!(row.capabilities.is_empty());
        assert!(row.public);
    }
    let open = lookup("session.open").unwrap();
    assert!(open.option_capabilities.is_empty());

    // Negative control: planting `session:write` on any session row violates the scope catalogue.
    let planted_scope = "session:write";
    assert!(
        session_rows().all(|r| r.capabilities.iter().all(|s| s.as_str() != planted_scope)),
        "no session row may require session:write"
    );
}

#[test]
fn focus_key_optional() {
    let focus = lookup("session.focus").unwrap();
    assert!(focus.key_optional);
    let raw_focus = lookup_input_schema("session.focus").unwrap();
    let derived_focus = Tree::parse(
        focus
            .input_schema_with_common_fields_json(raw_focus)
            .unwrap()
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(
        derived_focus
            .get("properties")
            .unwrap()
            .get("idempotency_key")
            .unwrap()
            .get("x-frob-key")
            .and_then(Tree::as_str),
        Some("optional")
    );

    for name in ["session.open", "session.close"] {
        let row = lookup(name).unwrap();
        assert!(!row.key_optional, "{name} requires idempotency_key");
        let raw = lookup_input_schema(name).unwrap();
        let derived = Tree::parse(
            row.input_schema_with_common_fields_json(raw)
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(
            derived
                .get("properties")
                .unwrap()
                .get("idempotency_key")
                .unwrap()
                .get("x-frob-key")
                .and_then(Tree::as_str),
            Some("required")
        );
    }
}

#[test]
fn open_inputs() {
    let row = lookup("session.open").unwrap();
    let raw = lookup_input_schema("session.open").unwrap();
    let derived = row.input_schema_with_common_fields_json(raw).unwrap();
    let doc = Tree::parse(derived.as_bytes()).unwrap();
    let props = doc.get("properties").unwrap();
    for field in ["scopes", "budget", "namespace"] {
        assert!(props.get(field).is_some(), "session.open missing {field}");
    }
    assert!(
        props.get("derive_from").is_none(),
        "session.open must never accept a raw token argument `derive_from`"
    );
    let schema = Schema::compile(doc).unwrap();
    assert!(
        schema
            .validate(&Tree::parse(br#"{"derive_from":"tok_raw"}"#).unwrap())
            .is_err(),
        "derive_from must be rejected by additionalProperties: false"
    );
}

#[test]
fn show_inputs() {
    let row = lookup("session.show").unwrap();
    let raw = lookup_input_schema("session.show").unwrap();
    let derived = row.input_schema_with_common_fields_json(raw).unwrap();
    let doc = Tree::parse(derived.as_bytes()).unwrap();
    let props = doc.get("properties").unwrap();
    for generated in ["cursor", "limit", "follow"] {
        assert!(
            props.get(generated).is_some(),
            "session.show missing generated paginated property `{generated}`"
        );
    }

    // Planted own `session` or own `limit` property must fail with common-property-shadowed.
    let shadowed_session = r#"{"$id":"frob.session.show.in/1","type":"object","properties":{"session":{"type":"string"}},"additionalProperties":false}"#;
    assert!(
        row.check_shadowing(shadowed_session).is_err(),
        "own `session` property must fail common-property-shadowed"
    );
    let shadowed_limit = r#"{"$id":"frob.session.show.in/1","type":"object","properties":{"limit":{"type":"integer"}},"additionalProperties":false}"#;
    assert!(
        row.check_shadowing(shadowed_limit).is_err(),
        "own `limit` property must fail common-property-shadowed"
    );
}

#[test]
fn mcp_names_one_to_one() {
    let expected = [
        ("session.close", "session_close"),
        ("session.focus", "session_focus"),
        ("session.open", "session_open"),
        ("session.show", "session_show"),
    ];
    let mut seen = BTreeSet::new();
    for row in &VERBS {
        assert!(seen.insert(row.tool_name()), "duplicate MCP tool name");
    }
    for (verb, tool) in expected {
        let row = lookup(verb).unwrap();
        assert_eq!(row.tool_name(), tool);
        assert_eq!(lookup_tool(tool).map(|e| e.name), Some(verb));
    }
}

#[test]
fn task_clusters_and_examples() {
    let mut tc_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &VERBS {
        for &tc in row.task_clusters {
            if tc != "base" {
                *tc_counts.entry(tc).or_insert(0) += 1;
            }
        }
    }
    for row in session_rows() {
        for &tc in row.task_clusters {
            if tc != "base" {
                assert!(tc_counts[tc] <= MAX_TOOLS_PER_TASK_CLUSTER);
            }
        }
        let raw = lookup_input_schema(row.name).unwrap();
        let schema_doc = Tree::parse(raw.as_bytes()).unwrap();
        let common = row.common_properties();
        assert!(!row.examples.is_empty());
        for example in row.examples {
            let tokens: Vec<String> = example
                .split_whitespace()
                .filter(|t| *t != "--json")
                .map(str::to_owned)
                .collect();
            let cli_path = row.cli_path();
            assert_eq!(tokens[0], "frob");
            assert_eq!(
                tokens[1..1 + cli_path.len()]
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                cli_path
            );
            let parsed = parse_arguments(&schema_doc, &common, &tokens[1 + cli_path.len()..])
                .unwrap_or_else(|e| panic!("{} example `{example}` failed parse: {e:?}", row.name));
            assert!(parsed.as_object().is_some());
        }
    }
}

#[test]
fn kind_behaviour() {
    for row in session_rows().filter(|r| r.kind == Kind::Mutate) {
        let raw = lookup_input_schema(row.name).unwrap();
        let derived = Tree::parse(
            row.input_schema_with_common_fields_json(raw)
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        let props = derived.get("properties").unwrap();
        assert!(props.get("idempotency_key").is_some());
        assert!(props.get("expected_parent").is_some());
    }

    #[cfg(feature = "handlers")]
    {
        use std::time::{SystemTime, UNIX_EPOCH};

        use frob_verbs::dispatch::{
            CommonArgs, Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request,
        };
        use frob_verbs::handlers::handler_table;

        let reg = embedded_registry().unwrap();
        let mut schemas = BTreeMap::new();
        for entry in session_rows() {
            let raw = lookup_input_schema(entry.name).unwrap();
            let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
            schemas.insert(
                entry.name.to_owned(),
                InputSchema::compile_for(entry, &merged, reg).unwrap(),
            );
        }
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let store = std::env::temp_dir()
            .join(format!(
                "frob-cluster-session-{}-{nanos}",
                std::process::id()
            ))
            .join("ledger.db");
        let pipeline = Pipeline::new(session_rows().copied().collect(), schemas, reg.clone());
        let dispatch = InProcess::new(pipeline, handler_table()).with_store_path(&store);
        let cx = DispatchCx::new();

        for (verb, body, key) in [
            (
                "session.open",
                r#"{"scopes":["design:write","sim:run"],"budget":{"gpu_s":600},"namespace":"ns-1"}"#,
                Some("k-open"),
            ),
            ("session.focus", r#"{"cluster":"orient"}"#, None),
            ("session.show", r#"{}"#, None),
            ("session.close", r#"{}"#, Some("k-close")),
        ] {
            let mut req = Request::new(verb, Tree::parse(body.as_bytes()).unwrap());
            if let Some(k) = key {
                req = req.with_common(CommonArgs {
                    idempotency_key: Some(k.to_owned()),
                    ..Default::default()
                });
            }
            let (_, env) = dispatch.submit(&cx, &req).unwrap().into_parts().unwrap();
            assert_eq!(
                env.exit().code(),
                0,
                "{verb} linked M0 session handler must exit 0: {}",
                env.as_str()
            );
            let out_id = format!("frob.{verb}.out/1");
            let out_doc = Tree::parse(lookup_schema(&out_id).unwrap().as_bytes()).unwrap();
            Schema::compile(out_doc)
                .unwrap()
                .validate(env.tree().get("result").unwrap())
                .unwrap_or_else(|e| panic!("{verb} result failed {out_id}: {e:?}"));
        }

        // Negative control: unknown cluster is refused with FROB-REF-802.
        let (_, bad) = dispatch
            .submit(
                &cx,
                &Request::new(
                    "session.focus",
                    Tree::parse(br#"{"cluster":"not-a-cluster"}"#).unwrap(),
                ),
            )
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(bad.exit().code(), 3);
        assert_eq!(bad.refusal_code(), Some("FROB-REF-802"));
    }
}

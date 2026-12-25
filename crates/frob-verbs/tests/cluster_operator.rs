//! `VERBS-operator` cluster registry and live M0 handler tests (`GATE-TETHER-02`, `BD-022`).
//!
//! Operates directly against the real generated `VERBS` table, embedded schemas,
//! embedded `RefusalRegistry`, and live `InProcess` operator handlers (zero mocks).

use std::collections::{BTreeMap, BTreeSet};

use frob_verbs::envelope::{Schema, Tree, embedded_registry};
use frob_verbs::registry::{
    Kind, MAX_TOOLS_PER_TASK_CLUSTER, Milestone, Scope, Tier, VERBS, VerbEntry, lookup,
    lookup_input_schema, lookup_schema, lookup_tool, parse_arguments,
};

fn operator_rows() -> impl Iterator<Item = &'static VerbEntry> {
    VERBS.iter().filter(|entry| entry.cluster == "operator")
}

fn check_operator_names(names: &[&str]) -> Result<(), String> {
    const EXPECTED: &[&str] = &["capabilities", "doctor", "robot-docs", "schema"];
    if names != EXPECTED {
        return Err(format!(
            "operator cluster rows {names:?} != expected {EXPECTED:?}"
        ));
    }
    Ok(())
}

#[test]
fn rows_present() {
    let names: Vec<&str> = operator_rows().map(|r| r.name).collect();
    check_operator_names(&names).expect("exact 4 operator rows present");

    // Planted extra row or removed row must fail.
    let mut with_extra = names.clone();
    with_extra.push("status");
    assert!(check_operator_names(&with_extra).is_err());

    let mut with_removed = names;
    with_removed.pop();
    assert!(check_operator_names(&with_removed).is_err());
}

#[test]
fn kinds_milestones_tiers() {
    let rows: Vec<_> = operator_rows().collect();
    assert_eq!(rows.len(), 4);
    for row in rows {
        assert_eq!(row.kind, Kind::Read, "{} must be read", row.name);
        assert_eq!(
            row.first_milestone,
            Milestone::M0,
            "{} must start at M0",
            row.name
        );
        assert_eq!(row.tier, Tier::S, "{} must be Solid (S)", row.name);
        assert!(row.idempotent, "{} must be idempotent", row.name);
        assert_eq!(row.owner, "frob-verbs");
    }
    assert!(lookup("capabilities").unwrap().paginated);
    assert!(!lookup("doctor").unwrap().paginated);
    assert!(!lookup("robot-docs").unwrap().paginated);
    assert!(!lookup("schema").unwrap().paginated);
}

#[test]
fn schemas_and_scopes() {
    for row in operator_rows() {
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
        assert!(
            row.capabilities.is_empty(),
            "{} must have empty capabilities",
            row.name
        );
        assert!(row.public, "{} must be public", row.name);
    }
}

#[test]
fn refusal_lists() {
    let reg = embedded_registry().expect("embedded refusals load");
    for row in operator_rows() {
        assert!(
            row.refusals.is_empty(),
            "{} chapter refusal list must be empty (got {:?})",
            row.name,
            row.refusals
        );
        let raw = lookup_input_schema(row.name).expect("input schema embedded");
        let codes: Vec<u16> = row
            .all_refusals_with(raw, reg)
            .into_iter()
            .map(|item| {
                assert!(
                    item.typed().and_then(|c| reg.row(c)).is_some(),
                    "{}: refusal {} must exist in registries/refusals.toml",
                    row.name,
                    item.code
                );
                item.code
            })
            .collect();
        let expected: &[u16] = if row.name == "capabilities" {
            &[720, 723, 724, 802, 806, 807, 808]
        } else {
            &[720, 723, 724, 802]
        };
        assert_eq!(codes, expected, "{} derived refusal mismatch", row.name);
    }

    // Negative control: planted 891 on `schema` disagrees with expected empty chapter list.
    let schema_row = lookup("schema").unwrap();
    let mut planted_chapter: Vec<u16> = schema_row.refusals.iter().map(|c| c.number()).collect();
    planted_chapter.push(891);
    assert_ne!(planted_chapter, Vec::<u16>::new());
}

/// The operator rows' rule: every row is public and needs no capability.
fn public_row_violation(row: &VerbEntry) -> Option<&'static str> {
    if !row.public {
        Some("not public")
    } else if !row.capabilities.is_empty() {
        Some("requires a capability")
    } else {
        None
    }
}

#[test]
fn public_rows() {
    for row in operator_rows() {
        assert_eq!(public_row_violation(row), None, "{}", row.name);
    }
    // Negative control: a real operator row planted with `operator:read` must break the rule.
    let mut planted = *operator_rows().next().expect("an operator row");
    planted.capabilities = &[Scope("operator:read")];
    assert_eq!(
        public_row_violation(&planted),
        Some("requires a capability")
    );
}

#[test]
fn inputs_by_row() {
    let check_props = |verb: &str, expected: &[&str]| {
        let row = lookup(verb).unwrap();
        let raw = lookup_input_schema(row.name).unwrap();
        let doc = Tree::parse(raw.as_bytes()).unwrap();
        let props = doc
            .get("properties")
            .and_then(Tree::as_object)
            .expect("properties object");
        let names: BTreeSet<&str> = props.iter().map(|(k, _)| k.as_str()).collect();
        for &prop in expected {
            assert!(
                names.contains(prop),
                "{verb}: missing input property `{prop}`"
            );
        }
    };
    check_props("doctor", &["section"]);
    check_props("capabilities", &["verb"]);
    check_props("robot-docs", &["cluster"]);
    check_props(
        "schema",
        &["id", "verb", "in", "out", "refusals", "verbs", "path_args"],
    );
}

#[test]
fn mcp_names_one_to_one() {
    let expected = [
        ("capabilities", "capabilities"),
        ("doctor", "doctor"),
        ("robot-docs", "robot_docs"),
        ("schema", "schema"),
    ];
    let all_tools: BTreeMap<String, &str> = VERBS.iter().map(|v| (v.tool_name(), v.name)).collect();
    assert_eq!(all_tools.len(), VERBS.len(), "global MCP tool collision");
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
    for row in operator_rows() {
        for &tc in row.task_clusters {
            if tc != "base" {
                assert!(
                    tc_counts[tc] <= MAX_TOOLS_PER_TASK_CLUSTER,
                    "task cluster `{tc}` exceeds {MAX_TOOLS_PER_TASK_CLUSTER} tools"
                );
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

#[cfg(feature = "handlers")]
mod live_handlers {
    use super::*;
    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request, SessionAuth, WireEnvelope,
    };
    use frob_verbs::handlers::handler_table;

    fn make_in_process() -> InProcess {
        let reg = embedded_registry().expect("embedded refusals");
        let mut schemas = BTreeMap::new();
        for entry in &VERBS {
            let raw = lookup_input_schema(entry.name).expect("input schema");
            let merged = entry
                .input_schema_with_common_fields_json(raw)
                .expect("derived schema");
            schemas.insert(
                entry.name.to_owned(),
                InputSchema::compile_for(entry, &merged, reg).expect("compile schema"),
            );
        }
        let pipeline = Pipeline::new(VERBS.to_vec(), schemas, reg.clone());
        InProcess::new(pipeline, handler_table())
    }

    fn run_req(dispatch: &InProcess, req: &Request) -> WireEnvelope {
        let (_, env) = dispatch
            .submit(&DispatchCx::new(), req)
            .expect("submit")
            .into_parts()
            .expect("terminal envelope");
        env
    }

    #[test]
    fn public_rows_unscoped_session_never_720() {
        let dispatch = make_in_process();
        let unscoped = SessionAuth::scoped("anon", std::iter::empty::<&str>());
        for row in operator_rows() {
            let req = Request::new(row.name, Tree::Obj(vec![])).with_auth(unscoped.clone());
            let env = run_req(&dispatch, &req);
            assert!(
                matches!(env.exit().code(), 0 | 2),
                "{} must answer 0 or 2 for unscoped session, got exit {} ({:?})",
                row.name,
                env.exit().code(),
                env.refusal_code()
            );
            assert_ne!(env.refusal_code(), Some("FROB-REF-720"));
        }
    }

    #[test]
    fn doctor_sections() {
        let dispatch = make_in_process();
        let ok = run_req(
            &dispatch,
            &Request::new(
                "doctor",
                Tree::parse(br#"{"section":["stack_receipt"]}"#).unwrap(),
            ),
        );
        assert_eq!(ok.exit().code(), 0);
        assert!(
            ok.tree()
                .get("result")
                .unwrap()
                .get("stack_receipt")
                .is_some()
        );

        let bad = run_req(
            &dispatch,
            &Request::new(
                "doctor",
                Tree::parse(br#"{"section":["kernelz"]}"#).unwrap(),
            ),
        );
        assert_eq!(bad.exit().code(), 3);
        assert_eq!(bad.refusal_code(), Some("FROB-REF-802"));
        assert_eq!(
            bad.tree()
                .get("refusal")
                .unwrap()
                .get("pointer")
                .and_then(Tree::as_str),
            Some("/section")
        );
    }

    #[test]
    fn doctor_outputs_validate_against_published_schema() {
        const SECTIONS: [&str; 6] = [
            "envelope_class",
            "linked_verbs_ratio",
            "mujoco_oracle",
            "sibling_canary",
            "stack_lock",
            "stack_receipt",
        ];

        let dispatch = make_in_process();
        let schema_env = run_req(
            &dispatch,
            &Request::new(
                "schema",
                Tree::parse(br#"{"verb":"doctor","out":true}"#).unwrap(),
            ),
        );
        assert_eq!(schema_env.exit().code(), 0);
        let published_out = schema_env
            .tree()
            .get("result")
            .and_then(|r| r.get("schema"))
            .expect("schema doctor --out returns /result/schema")
            .clone();
        let out_schema = Schema::compile(published_out).expect("compile doctor out schema");

        let help = frob_verbs::operator::help(
            lookup("doctor").unwrap(),
            embedded_registry().expect("embedded refusals"),
        )
        .expect("operator::help(doctor)");
        let help_wire = frob_verbs::dispatch::WireEnvelope::from_envelope(
            &help,
            embedded_registry().expect("embedded refusals"),
        )
        .expect("help wire");
        let env_schema = Schema::compile(
            help_wire
                .tree()
                .get("result")
                .and_then(|r| r.get("output_schema"))
                .expect("help output_schema")
                .clone(),
        )
        .expect("compile doctor envelope schema");

        let full = run_req(&dispatch, &Request::new("doctor", Tree::Obj(vec![])));
        assert_eq!(full.exit().code(), 0);
        env_schema
            .validate(full.tree())
            .expect("full doctor envelope validates");
        let full_result = full.tree().get("result").unwrap();
        out_schema
            .validate(full_result)
            .expect("full doctor result validates");

        for section in SECTIONS {
            let arg = format!(r#"{{"section":[{section:?}]}}"#);
            let single = run_req(
                &dispatch,
                &Request::new("doctor", Tree::parse(arg.as_bytes()).unwrap()),
            );
            assert_eq!(single.exit().code(), 0);
            env_schema
                .validate(single.tree())
                .unwrap_or_else(|e| panic!("doctor section `{section}` envelope failed: {e:?}"));
            let res = single.tree().get("result").unwrap();
            out_schema
                .validate(res)
                .unwrap_or_else(|e| panic!("doctor section `{section}` result failed: {e:?}"));

            let mut mutated = res.clone();
            if let Tree::Obj(top) = &mut mutated
                && let Some((_, Tree::Obj(inner))) = top.iter_mut().find(|(k, _)| k == section)
            {
                inner[0].0.push_str("_renamed");
            }
            assert!(
                out_schema.validate(&mutated).is_err(),
                "renamed key inside `{section}` must fail doctor output schema"
            );
        }

        // Also validate non-empty meter totals and reject renamed meter fields.
        let populated_meter = Tree::parse(
            br#"{"envelope_class":{"in_force":"E0","meter":{"worlds_stepped":960,"totals":{"adhoc":{"rows":1,"device_us":1500000,"device_seconds":1.5}}},"max_ram_gib":16,"max_cores":8,"max_wall_s":3600,"repairs":["frob doctor --section envelope_class --json"],"status":"ok","findings":[]}}"#,
        )
        .unwrap();
        out_schema
            .validate(&populated_meter)
            .expect("populated meter totals validate");

        let renamed_meter_key = Tree::parse(
            br#"{"envelope_class":{"in_force":"E0","meter":{"worlds_stepped_renamed":960,"totals":{}},"max_ram_gib":16,"max_cores":8,"max_wall_s":3600,"repairs":["frob doctor --section envelope_class --json"],"status":"ok","findings":[]}}"#,
        )
        .unwrap();
        assert!(
            out_schema.validate(&renamed_meter_key).is_err(),
            "renamed meter key must fail doctor output schema"
        );
    }

    #[test]
    fn schema_positional_verb_equals_flag() {
        let dispatch = make_in_process();
        let pos = run_req(
            &dispatch,
            &Request::new(
                "schema",
                Tree::parse(br#"{"id":"doctor","out":true}"#).unwrap(),
            ),
        );
        let flag = run_req(
            &dispatch,
            &Request::new(
                "schema",
                Tree::parse(br#"{"verb":"doctor","out":true}"#).unwrap(),
            ),
        );
        assert_eq!(pos.exit().code(), 0);
        assert_eq!(pos.as_str(), flag.as_str());

        let by_id = run_req(
            &dispatch,
            &Request::new(
                "schema",
                Tree::parse(br#"{"id":"frob.envelope/1"}"#).unwrap(),
            ),
        );
        assert_eq!(by_id.exit().code(), 0);

        let typo = run_req(
            &dispatch,
            &Request::new("schema", Tree::parse(br#"{"id":"doctr"}"#).unwrap()),
        );
        assert_eq!(typo.exit().code(), 3);
        assert_eq!(typo.refusal_code(), Some("FROB-REF-802"));
        let refusal = typo.tree().get("refusal").unwrap();
        assert_eq!(refusal.get("pointer").and_then(Tree::as_str), Some("/id"));
        assert!(
            refusal
                .get("observed")
                .and_then(Tree::as_str)
                .unwrap()
                .contains("doctor")
        );
    }

    #[test]
    fn schema_bare_equals_refusals() {
        let dispatch = make_in_process();
        let bare = run_req(&dispatch, &Request::new("schema", Tree::Obj(vec![])));
        let explicit = run_req(
            &dispatch,
            &Request::new("schema", Tree::parse(br#"{"refusals":true}"#).unwrap()),
        );
        assert_eq!(bare.exit().code(), 0);
        assert_eq!(bare.as_str(), explicit.as_str());
        let rows = bare
            .tree()
            .get("result")
            .unwrap()
            .get("refusals")
            .and_then(Tree::as_array)
            .unwrap();
        assert_eq!(rows.len(), embedded_registry().unwrap().rows().len());
    }

    #[test]
    fn schema_list_forms_generated() {
        let dispatch = make_in_process();
        let verbs_list = run_req(
            &dispatch,
            &Request::new("schema", Tree::parse(br#"{"verbs":true}"#).unwrap()),
        );
        assert_eq!(verbs_list.exit().code(), 0);
        let rows = verbs_list
            .tree()
            .get("result")
            .unwrap()
            .get("verbs")
            .and_then(Tree::as_array)
            .unwrap();
        assert_eq!(rows.len(), VERBS.len());

        let path_args = run_req(
            &dispatch,
            &Request::new("schema", Tree::parse(br#"{"path_args":true}"#).unwrap()),
        );
        assert_eq!(path_args.exit().code(), 0);
        assert!(
            path_args
                .tree()
                .get("result")
                .unwrap()
                .get("path_args")
                .and_then(Tree::as_array)
                .is_some()
        );

        let two_forms = run_req(
            &dispatch,
            &Request::new(
                "schema",
                Tree::parse(br#"{"refusals":true,"verbs":true}"#).unwrap(),
            ),
        );
        assert_eq!(two_forms.exit().code(), 3);
        assert_eq!(two_forms.refusal_code(), Some("FROB-REF-802"));
    }

    #[test]
    fn capabilities_milestone_forms() {
        let dispatch = make_in_process();
        let env = run_req(&dispatch, &Request::new("capabilities", Tree::Obj(vec![])));
        assert_eq!(env.exit().code(), 0);
        let res = env.tree().get("result").unwrap();
        let caps = res.get("capabilities").and_then(Tree::as_array).unwrap();
        // One row per verb, then the frame-typing kernel, which is not a verb.
        let (frame, verbs) = caps.split_last().expect("frame kernel");
        assert_eq!(verbs.len(), VERBS.len());
        assert!(verbs.iter().all(|cap| cap.get("verb").is_some()));
        assert_eq!(
            frame.get("id").and_then(Tree::as_str),
            Some("cap:frame-typing")
        );
        assert!(frame.get("verb").is_none());
        assert!(res.get("gates").is_none());
        assert!(res.get("devices").is_none());
        for cap in caps {
            assert_ne!(
                cap.get("status").and_then(Tree::as_str),
                Some("implemented"),
                "BD-022 fail-closed source must never mark a verb implemented"
            );
        }
    }

    #[test]
    fn kind_behaviour() {
        #[cfg(not(feature = "referee"))]
        {
            let dispatch = make_in_process();
            // `sim.replay` remains unlinked without `referee` and exercises step-6 FROB-REF-724.
            let env = run_req(
                &dispatch,
                &Request::new(
                    "sim.replay",
                    Tree::parse(br#"{"run":"r:19e2","world":311,"idempotency_key":"op-724"}"#)
                        .unwrap(),
                ),
            );
            assert_eq!(env.exit().code(), 5);
            assert_eq!(env.refusal_code(), Some("FROB-REF-724"));
        }

        #[cfg(feature = "referee")]
        {
            // Step-6 unlinked-verb gate still returns FROB-REF-724 (exit 5) when no handler is bound.
            let reg = embedded_registry().expect("embedded refusals");
            let mut schemas = BTreeMap::new();
            for entry in &VERBS {
                let raw = lookup_input_schema(entry.name).expect("input schema");
                let merged = entry
                    .input_schema_with_common_fields_json(raw)
                    .expect("derived schema");
                schemas.insert(
                    entry.name.to_owned(),
                    InputSchema::compile_for(entry, &merged, reg).expect("compile schema"),
                );
            }
            let empty_dispatch = InProcess::new(
                Pipeline::new(VERBS.to_vec(), schemas, reg.clone()),
                frob_verbs::dispatch::HandlerTable::new(),
            );
            let unlinked = run_req(
                &empty_dispatch,
                &Request::new(
                    "sim.replay",
                    Tree::parse(br#"{"run":"r:19e2","world":311,"idempotency_key":"op-724"}"#)
                        .unwrap(),
                ),
            );
            assert_eq!(unlinked.exit().code(), 5);
            assert_eq!(unlinked.refusal_code(), Some("FROB-REF-724"));

            // With `referee` enabled, `sim.replay` is linked: `.fmcw` refuses FROB-REF-724 (exit 5)
            // and a missing recorded run refuses FROB-REF-802 (exit 3).
            let dispatch = make_in_process();
            let fmcw = run_req(
                &dispatch,
                &Request::new(
                    "sim.replay",
                    Tree::parse(br#"{"episode":"counter.fmcw","idempotency_key":"op-fmcw"}"#)
                        .unwrap(),
                ),
            );
            assert_eq!(fmcw.exit().code(), 5);
            assert_eq!(fmcw.refusal_code(), Some("FROB-REF-724"));

            let missing = run_req(
                &dispatch,
                &Request::new(
                    "sim.replay",
                    Tree::parse(br#"{"run":"r:19e2","world":311,"idempotency_key":"op-missing"}"#)
                        .unwrap(),
                ),
            );
            assert_eq!(missing.exit().code(), 3);
            assert_eq!(missing.refusal_code(), Some("FROB-REF-802"));
        }
    }
}

use frob_verbs::envelope::{Schema, Tree, embedded_registry};
use frob_verbs::registry::{
    Kind, Milestone, Tier, VERBS, VerbEntry, lookup, lookup_schema, lookup_tool,
};

fn sim_rows() -> impl Iterator<Item = &'static VerbEntry> {
    VERBS.iter().filter(|entry| entry.cluster == "sim")
}

#[test]
fn rows_present() {
    let expected = [
        (
            "sim.estimate",
            Kind::Read,
            Milestone::M2,
            "sim:read",
            &["simulate", "learn", "fleet"][..],
        ),
        (
            "sim.replay",
            Kind::Run,
            Milestone::M2,
            "sim:run",
            &["simulate", "runs"][..],
        ),
        (
            "sim.run",
            Kind::Run,
            Milestone::M0,
            "sim:run",
            &["simulate"][..],
        ),
    ];
    assert_eq!(sim_rows().count(), expected.len());
    for (row, (name, kind, milestone, scope, clusters)) in sim_rows().zip(expected) {
        assert_eq!(
            (row.name, row.kind, row.first_milestone, row.tier),
            (name, kind, milestone, Tier::S)
        );
        assert_eq!(
            row.capabilities
                .iter()
                .map(|scope| scope.as_str())
                .collect::<Vec<_>>(),
            [scope]
        );
        assert_eq!(row.task_clusters, clusters);
        assert_eq!(
            lookup_tool(&row.tool_name()).map(|entry| entry.name),
            Some(name)
        );
        assert_eq!(row.idempotent, kind == Kind::Read);
        assert!(
            row.examples
                .iter()
                .all(|example| example.starts_with(&format!("frob {} ", row.cli_path().join(" "))))
        );
        if kind == Kind::Run {
            assert!(
                row.examples
                    .iter()
                    .all(|example| example.split_whitespace().any(|arg| arg == "--key"))
            );
            assert_eq!(row.wait.map(|wait| wait.cli), Some("to-completion"));
        }
    }
}

#[test]
fn schemas_and_refusal_lists() {
    let registry = embedded_registry().unwrap();
    for row in sim_rows() {
        for (kind, id) in [("in", row.input_schema), ("out", row.output_schema)] {
            assert_eq!(id.as_str(), format!("frob.{}.{kind}/1", row.name));
            let document = Tree::parse(lookup_schema(id.as_str()).unwrap().as_bytes()).unwrap();
            let example = &document.get("examples").and_then(Tree::as_array).unwrap()[0];
            Schema::compile(document.clone())
                .unwrap()
                .validate(example)
                .unwrap();
        }
        let raw = lookup_schema(row.input_schema.as_str()).unwrap();
        let expected = if row.name == "sim.run" {
            &[
                102, 103, 111, 125, 701, 702, 703, 704, 720, 723, 724, 734, 761, 790, 802, 803,
                805, 808, 816,
            ][..]
        } else if row.kind == Kind::Run {
            &[701, 702, 703, 704, 720, 723, 724, 761, 802, 803, 805, 808][..]
        } else {
            &[720, 723, 724, 802, 808][..]
        };
        let codes = row.all_refusals_with(raw, registry);
        assert_eq!(
            codes.iter().map(|item| item.code).collect::<Vec<_>>(),
            expected
        );
        assert!(
            codes
                .iter()
                .all(|item| item.typed().and_then(|code| registry.row(code)).is_some())
        );
    }
}

#[test]
fn m0_run_input_contract() {
    let row = lookup("sim.run").unwrap();
    let raw = lookup_schema(row.input_schema.as_str()).unwrap();
    let derived = row.input_schema_with_common_fields_json(raw).unwrap();
    let doc = Tree::parse(derived.as_bytes()).unwrap();
    assert_eq!(
        doc.get("x-frob-cli")
            .unwrap()
            .get("positional")
            .unwrap()
            .as_array()
            .unwrap(),
        [Tree::Str("design".into())]
    );
    let properties = doc.get("properties").unwrap();
    for flag in [
        "sync_wait_ms",
        "idempotency_key",
        "budget",
        "estimate_only",
        "on_cancel",
        "envelope_scope",
    ] {
        assert!(properties.get(flag).is_some(), "missing {flag}");
    }
    assert_eq!(
        properties
            .get("idempotency_key")
            .unwrap()
            .get("x-frob-key")
            .and_then(Tree::as_str),
        Some("required")
    );
    // The served properties are exactly the raw schema's (conformance-only
    // ones only in a conformance build) plus the derived common properties.
    // Names, not a count, so a schema that gains a property needs no edit here
    // while a dropped or invented property still fails.
    let raw_doc = Tree::parse(raw.as_bytes()).unwrap();
    let mut want: std::collections::BTreeSet<String> = raw_doc
        .get("properties")
        .and_then(Tree::as_object)
        .unwrap()
        .iter()
        .map(|(name, _)| name.clone())
        .filter(|name| {
            cfg!(feature = "conformance") || !row.conformance_only.contains(&name.as_str())
        })
        .collect();
    want.extend(row.common_properties().iter().map(|p| p.name.to_owned()));
    let got: std::collections::BTreeSet<String> = properties
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    assert_eq!(got, want);
    assert_eq!(
        properties.get("perturb_ulp").is_some(),
        cfg!(feature = "conformance"),
        "perturb_ulp is served only in a conformance build"
    );
    let schema = Schema::compile(doc).unwrap();
    let validate = |json: &str| {
        schema
            .validate(&Tree::parse(json.as_bytes()).unwrap())
            .is_ok()
    };
    for json in [
        r#"{"design":"g1","tier":"referee","seconds":"1/48","seed":"18446744073709551615"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:0"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:0.4"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:1.25"}"#,
        r#"{"design":"g1","tier":"batch-cpu"}"#,
    ] {
        assert!(validate(json), "{json}");
    }
    for json in [
        r#"{"design":"g1","tier":"refere"}"#,
        r#"{"design":"g1","tier":"referee","seconds":"0"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:-1"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:NaN"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:1e2"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:01"}"#,
        r#"{"design":"g1","tier":"referee","seed":"-1"}"#,
        r#"{"design":"g1","tier":"referee","fixture":"g1"}"#,
        r#"{"design":"g1","tier":"referee","sync_wait_ms":30001}"#,
    ] {
        assert!(!validate(json), "{json}");
    }
    assert_eq!(
        validate(r#"{"design":"g1","tier":"referee","perturb_ulp":"q0"}"#),
        cfg!(feature = "conformance")
    );
}

#[test]
fn ground_reports_a_decision_only_with_a_solved_friction() {
    let row = lookup("sim.run").unwrap();
    let raw = lookup_schema(row.output_schema.as_str()).unwrap();
    let doc = Tree::parse(raw.as_bytes()).unwrap();
    let ground = ["properties", "scene", "properties", "ground"]
        .into_iter()
        .fold(&doc, |tree, key| tree.get(key).unwrap());
    let schema = Schema::compile(ground.clone()).unwrap();
    schema.validate(&Tree::Null).unwrap();
    let solved = r#"{"least":0.4,"most":0.4}"#;
    for (value, source, valid) in [
        ("null", "null", true),
        (solved, r#""floor""#, true),
        (solved, "null", false),
        ("null", r#""floor""#, false),
    ] {
        let json = format!(
            r#"{{"height_m":0,"friction":0.4,"solved_friction":{value},"decided_by":{source}}}"#
        );
        let result = schema.validate(&Tree::parse(json.as_bytes()).unwrap());
        assert_eq!(result.is_ok(), valid, "{json} {result:?}");
    }
}

// The NC-2692 runner selects these laws in a debug build with referee and planted.
// Measure translation through the shared dispatcher before inspecting any reported mu.
#[cfg(feature = "referee")]
fn slider_distance(mu: f64) {
    use frob_chronicle::m0;
    use frob_verbs::dispatch::{
        CommonArgs, Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;

    let entry = lookup("sim.run").unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
    let registry = embedded_registry().unwrap();
    let schema = InputSchema::compile_for(entry, &merged, registry).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [(entry.name.to_owned(), schema)].into(),
        registry.clone(),
    );
    let trace = m0::new_trace(m0::unix_ms()).unwrap();
    let store = std::env::temp_dir().join(format!("frob-slider-{trace}.db"));
    let runner = InProcess::new(pipeline, handler_table()).with_store_path(store);
    let json = format!(
        r#"{{"design":"tests/fixtures/slider.xml","tier":"referee","scene":"flat:{mu}","hold":"home","seconds":"1.5"}}"#
    );
    let req =
        Request::new(entry.name, Tree::parse(json.as_bytes()).unwrap()).with_common(CommonArgs {
            idempotency_key: Some(format!("slider-{mu}")),
            ..Default::default()
        });
    let stream = runner.submit(&DispatchCx::new(), &req).unwrap();
    let (_, env) = stream.into_parts().unwrap();
    assert_eq!(env.exit().code(), 0, "{}", env.as_str());
    let scene = env.tree().get("result").unwrap().get("scene").unwrap();
    let distance = scene
        .get("base")
        .unwrap()
        .get("displacement_xy_m")
        .unwrap()
        .as_f64()
        .unwrap();
    let expected = 2.0 * 2.0 / (2.0 * mu * 9.81);
    assert!(
        (distance / expected - 1.0).abs() < 0.02,
        "sliding box on floor {mu} stopped at {distance} m, expected {expected} m"
    );
}

#[cfg(feature = "referee")]
#[test]
fn flat_floor_priority_at_point_two() {
    slider_distance(0.2);
}

#[cfg(feature = "referee")]
#[test]
fn flat_floor_priority_at_point_four() {
    slider_distance(0.4);
}

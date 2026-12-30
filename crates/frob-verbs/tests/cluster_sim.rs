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
                102, 103, 111, 125, 421, 701, 702, 703, 704, 720, 723, 724, 734, 761, 790, 802,
                803, 805, 808, 816, 902,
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
        r#"{"design":"g1","tier":"referee","scene":"worlds/stairs.fscene"}"#,
        r#"{"design":"g1","tier":"batch-cpu"}"#,
        r#"{"design":"g1","tier":"batch-cpu","workers":8,"world_addr":4294967295}"#,
        r#"{"design":"g1","tier":"batch-cpu","workers":9}"#,
        r#"{"design":"g1","tier":"batch-cpu","workers":512}"#,
        r#"{"designs":["g1","quadruped-12"],"tier":"batch-cpu","worlds_per_design":8}"#,
    ] {
        assert!(validate(json), "{json}");
    }
    for json in [
        r#"{"design":"g1","tier":"refere"}"#,
        r#"{"design":"g1","tier":"referee","seconds":"0"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:"}"#,
        r#"{"design":"g1","tier":"referee","scene":"stairs"}"#,
        r#"{"design":"g1","tier":"referee","scene":".fscene"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:-1"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:NaN"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:1e2"}"#,
        r#"{"design":"g1","tier":"referee","scene":"flat:01"}"#,
        r#"{"design":"g1","tier":"referee","seed":"-1"}"#,
        r#"{"design":"g1","tier":"referee","fixture":"g1"}"#,
        r#"{"design":"g1","tier":"referee","sync_wait_ms":30001}"#,
        r#"{"tier":"batch-cpu"}"#,
        r#"{"design":"g1","designs":["g1"],"tier":"batch-cpu"}"#,
        r#"{"designs":[],"tier":"batch-cpu"}"#,
        r#"{"designs":["g1"],"tier":"referee"}"#,
        r#"{"designs":["g1"],"tier":"batch-cpu","worlds":1}"#,
        r#"{"design":"g1","tier":"batch-cpu","worlds_per_design":1}"#,
        r#"{"design":"g1","tier":"batch-cpu","world_addr":3,"worlds":2}"#,
        r#"{"design":"g1","tier":"batch-cpu","world_addr":4294967296}"#,
        r#"{"design":"g1","tier":"batch-cpu","workers":0}"#,
        r#"{"design":"g1","tier":"batch-cpu","workers":513}"#,
        r#"{"design":"g1","tier":"gpu-cuda","workers":2}"#,
        r#"{"design":"g1","tier":"batch-cpu","seed":"1","run_seed":"1"}"#,
        r#"{"design":"g1","tier":"batch-cpu","world":2}"#,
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
    let ground = [
        "$defs",
        "run",
        "properties",
        "scene",
        "properties",
        "ground",
    ]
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

#[test]
fn batch_defaults_resolve_to_one_admitted_world_count_and_one_digest() {
    use frob_verbs::dispatch::{InputSchema, Pipeline, Request};
    let entry = lookup("sim.run").unwrap();
    let registry = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = InputSchema::compile_for(entry, raw, registry).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [(entry.name.to_owned(), schema)].into(),
        registry.clone(),
    );
    let resolve = |input: &str| {
        let req = Request::new(entry.name, Tree::parse(input.as_bytes()).unwrap());
        let resolved = pipeline.prepare(&req).unwrap().unwrap();
        Schema::compile(Tree::parse(raw.as_bytes()).unwrap())
            .unwrap()
            .validate(&resolved.args)
            .unwrap();
        resolved
    };
    let list = resolve(r#"{"tier":"batch-cpu","designs":["g1"]}"#);
    let explicit =
        resolve(r#"{"tier":"batch-cpu","designs":["g1"],"worlds_per_design":1,"workers":4}"#);
    assert!(list.args.get("worlds").is_none());
    assert_eq!(
        list.args.get("worlds_per_design").and_then(Tree::as_int53),
        Some(1)
    );
    assert_eq!(list.digest, explicit.digest);
    let single = resolve(r#"{"tier":"batch-cpu","design":"g1"}"#);
    assert!(single.args.get("worlds_per_design").is_none());
    assert_eq!(single.args.get("worlds").and_then(Tree::as_int53), Some(1));
}

#[test]
fn batch_grammar_preserves_lists_and_rejects_a_flag_for_the_positional_design() {
    use frob_verbs::registry::parse_arguments;
    let entry = lookup("sim.run").unwrap();
    let schema = Tree::parse(
        lookup_schema(entry.input_schema.as_str())
            .unwrap()
            .as_bytes(),
    )
    .unwrap();
    let parse = |args: &[&str]| {
        let args: Vec<_> = args.iter().map(|s| s.to_string()).collect();
        parse_arguments(&schema, &entry.common_properties(), &args)
    };
    let parsed = parse(&[
        "--designs",
        "a.xml,b.xml",
        "--designs",
        "g1",
        "--tier",
        "batch-cpu",
        "--worlds-per-design",
        "8",
        "--workers",
        "4",
    ])
    .unwrap();
    assert_eq!(
        parsed.get("designs"),
        Some(&Tree::parse(br#"["a.xml","b.xml","g1"]"#).unwrap())
    );
    assert_eq!(
        parsed.get("worlds_per_design").and_then(Tree::as_int53),
        Some(8)
    );
    for bad in ["--design", "--run-seed", "--world"] {
        assert!(parse(&[bad, "1", "--tier", "batch-cpu"]).is_err(), "{bad}");
    }
}

#[cfg(feature = "referee")]
fn batch_store() -> std::path::PathBuf {
    use frob_chronicle::m0;
    let trace = m0::new_trace(m0::unix_ms()).unwrap();
    std::env::temp_dir().join(format!("frob-batch-{trace}.db"))
}

/// An hour of a sliding box does not fit into five seconds.
#[cfg(feature = "referee")]
#[test]
fn a_cell_that_runs_out_of_time_has_no_record() {
    let store = batch_store();
    let plan = "target/half-an-episode.jsonl";
    let line = r#"{"design":"tests/fixtures/slider.xml","scene":"flat:0.4","seconds":"3600"}"#;
    std::fs::create_dir_all("target").unwrap();
    std::fs::write(plan, line).unwrap();
    let body = format!(r#"{{"cells":"{plan}"}}"#);
    let budget = Tree::parse(br#"{"wall_s":5}"#).unwrap();
    let (code, answer) = call(&store, "eval.run", &body, "half", Some(budget));
    let result = answer.get("result").unwrap();
    let row = &result.get("rows").and_then(Tree::as_array).unwrap()[0];
    let status = row.get("status").and_then(Tree::as_str);
    assert!(
        status == Some("not-run"),
        "RC2-11 half an episode has a record"
    );
    assert_eq!(result.get("complete"), Some(&Tree::Bool(false)));
    assert_eq!(code, 2);
}

#[cfg(feature = "referee")]
fn batch_call(store: &std::path::Path, body: &str, key: &str, code: u8) -> Tree {
    let (got, answer) = call(store, "sim.run", body, key, None);
    assert_eq!(got, code, "{answer:?}");
    answer
}

#[cfg(feature = "referee")]
fn call(
    store: &std::path::Path,
    verb: &str,
    body: &str,
    key: &str,
    budget: Option<Tree>,
) -> (u8, Tree) {
    use frob_verbs::dispatch::{
        CommonArgs, Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    let entry = lookup(verb).unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
    let registry = embedded_registry().unwrap();
    let schema = InputSchema::compile_for(entry, &merged, registry).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [(entry.name.to_owned(), schema)].into(),
        registry.clone(),
    );
    let runner = InProcess::new(pipeline, handler_table()).with_store_path(store);
    let req =
        Request::new(entry.name, Tree::parse(body.as_bytes()).unwrap()).with_common(CommonArgs {
            idempotency_key: Some(key.to_owned()),
            budget,
            ..Default::default()
        });
    let (_, env) = runner
        .submit(&DispatchCx::new(), &req)
        .unwrap()
        .into_parts()
        .unwrap();
    (env.exit().code(), env.tree().clone())
}

#[cfg(feature = "referee")]
fn batch_rows(envelope: &Tree) -> &[Tree] {
    envelope
        .get("result")
        .unwrap()
        .get("batch")
        .unwrap()
        .get("rows")
        .unwrap()
        .as_array()
        .unwrap()
}

#[cfg(feature = "referee")]
#[test]
fn batch_cpu_permutation_preserves_each_addressed_terminal_digest() {
    use std::collections::BTreeMap;
    let store = batch_store();
    let ordered = |list: &str, key: &str| {
        let body = format!(
            r#"{{"designs":[{list}],"worlds_per_design":2,"tier":"batch-cpu","hold":"home","workers":2,"seconds":"0.02","seed":"101"}}"#
        );
        let answer = batch_call(&store, &body, key, 0);
        let mut found = BTreeMap::new();
        for row in batch_rows(&answer) {
            let id = row.get("design_id").unwrap().as_str().unwrap().to_owned();
            let world = row.get("world").unwrap().as_int53().unwrap();
            let digest = row
                .get("final_state_digest")
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned();
            assert_eq!(digest.len(), 64);
            assert!(found.insert((id, world), digest).is_none());
        }
        assert_eq!(found.len(), 4);
        found
    };
    let a = ordered(r#""g1","quadruped-12""#, "forward");
    let b = ordered(r#""quadruped-12","g1""#, "reverse");
    assert!(a.keys().eq(b.keys()));
    assert!(
        a == b,
        "RC2-03 reversed designs changed an addressed terminal digest"
    );
}

#[cfg(feature = "referee")]
#[test]
fn batch_cpu_distinguishes_grammar_from_capacity_without_creating_a_store() {
    let store = batch_store();
    for (width, exit, code) in [
        (0, 3, "FROB-REF-802"),
        (9, 4, "FROB-REF-761"),
        (512, 4, "FROB-REF-761"),
        (513, 3, "FROB-REF-802"),
    ] {
        let body = format!(r#"{{"design":"g1","tier":"batch-cpu","workers":{width}}}"#);
        let env = batch_call(&store, &body, "batch-width", exit);
        let refusal = env.get("refusal").unwrap();
        assert_eq!(refusal.get("code").and_then(Tree::as_str), Some(code));
        if exit == 4 {
            assert_eq!(
                refusal.get("pointer").and_then(Tree::as_str),
                Some("/workers")
            );
            let observed = refusal.get("observed").and_then(Tree::as_str).unwrap();
            assert!(observed.contains(&format!(" cores={width} ")));
            let required = refusal.get("required").and_then(Tree::as_str).unwrap();
            assert!(required.starts_with("E0 ") && required.contains(" cores=8 "));
            assert_eq!(
                refusal
                    .get("repairs")
                    .and_then(Tree::as_array)
                    .unwrap()
                    .len(),
                4
            );
        }
        assert!(!store.exists());
    }
    // With one worker, the 4096 loads alone exceed E0 even if stepping is free.
    for (body, pointer) in [
        (
            r#"{"design":"g1","tier":"batch-cpu","worlds":4096,"workers":1,"seconds":"0.02"}"#,
            "/worlds",
        ),
        (
            r#"{"designs":["g1","quadruped-12"],"tier":"batch-cpu","worlds_per_design":2048,"workers":1,"seconds":"0.02"}"#,
            "/worlds_per_design",
        ),
    ] {
        let env = batch_call(&store, body, "batch-wall", 4);
        let refusal = env.get("refusal").unwrap();
        assert_eq!(
            refusal.get("code").and_then(Tree::as_str),
            Some("FROB-REF-761")
        );
        assert_eq!(refusal.get("pointer").and_then(Tree::as_str), Some(pointer));
        let required = refusal.get("required").and_then(Tree::as_str).unwrap();
        assert!(required.contains("wall=3600 s"));
        assert!(!store.exists());
    }
}

#[cfg(feature = "referee")]
#[test]
fn batch_cpu_plain_g1_uses_the_contact_profile_that_free_flight_refuses() {
    let store = batch_store();
    let input = |tier: &str| {
        format!(
            r#"{{"design":"g1","tier":"{tier}","seconds":"0.05","contact_profile":"round-newton-impratio100"}}"#
        )
    };
    let refused = batch_call(&store, &input("referee"), "free-no-contact", 3);
    let refusal = refused.get("refusal").unwrap();
    assert_eq!(
        refusal.get("code").and_then(Tree::as_str),
        Some("FROB-REF-802")
    );
    assert_eq!(
        refusal.get("pointer").and_then(Tree::as_str),
        Some("/contact_profile")
    );
    assert!(!store.exists());
    let answer = batch_call(&store, &input("batch-cpu"), "batch-g1-profile", 0);
    let batch = answer.get("result").unwrap().get("batch").unwrap();
    let profile = batch.get("contact_profile").unwrap();
    assert_eq!(
        profile.get("name").and_then(Tree::as_str),
        Some("round-newton-impratio100")
    );
    assert_eq!(batch.get("completed").and_then(Tree::as_int53), Some(1));
}

#[cfg(feature = "referee")]
#[test]
fn batch_cpu_records_the_selected_profile_and_binds_it_to_run_and_request() {
    let store = batch_store();
    let input = |profile: &str| {
        format!(
            r#"{{"design":"quadruped-12","hold":"home","tier":"batch-cpu","seconds":"0.02","workers":1,"contact_profile":"{profile}"}}"#
        )
    };
    let measure = |profile: &str, key: &str| {
        let env = batch_call(&store, &input(profile), key, 0);
        let result = env.get("result").unwrap();
        let row = result.get("batch").unwrap().get("contact_profile").unwrap();
        assert_eq!(row.get("name").and_then(Tree::as_str), Some(profile));
        let argv = result
            .get("recorded_command")
            .and_then(Tree::as_array)
            .unwrap();
        assert!(argv.windows(2).any(|args| {
            args[0].as_str() == Some("--contact-profile") && args[1].as_str() == Some(profile)
        }));
        (
            result.get("run").unwrap().as_str().unwrap().to_owned(),
            row.get("digest").unwrap().as_str().unwrap().to_owned(),
        )
    };
    let (newton, newton_profile) = measure("round-newton", "batch-newton");
    let (pgs, pgs_profile) = measure("round-pgs-noslip-stiff", "batch-pgs");
    assert_ne!(newton_profile, pgs_profile);
    assert_ne!(newton, pgs);
    let mismatch = batch_call(&store, &input("round-pgs-noslip-stiff"), "batch-newton", 7);
    assert_eq!(
        mismatch
            .get("refusal")
            .unwrap()
            .get("code")
            .and_then(Tree::as_str),
        Some("FROB-REF-803")
    );
}

#[cfg(feature = "referee")]
#[test]
fn batch_cpu_worker_change_replays_the_same_key_without_charging_or_writing_again() {
    use frob_chronicle::m0::{self, TableId};
    use frob_verbs::envelope_meter::Meter;
    let store = batch_store();
    let body = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":3,"seconds":"0.02","seed":"999","workers":1}"#;
    let key = "batch-change-workers";
    let first = batch_call(&store, body, key, 0);
    assert_eq!(batch_rows(&first).len(), 3);
    let result = first.get("result").unwrap();
    let evidence = first.get("evidence").unwrap();
    for (field, value) in [
        ("tier", "batch-cpu"),
        ("class", "Estimated"),
        ("determinism", "D2"),
        ("reality", "no-claim"),
    ] {
        assert_eq!(evidence.get(field).and_then(Tree::as_str), Some(value));
    }
    for field in [
        "execution_authorized",
        "hardware_safety_signoff",
        "sim_to_real_certified",
    ] {
        assert_eq!(result.get(field), Some(&Tree::Bool(false)));
    }
    let run = result.get("run").unwrap().as_str().unwrap();
    let sequence = {
        let ledger = m0::open(&store).unwrap();
        for (w, row) in batch_rows(&first).iter().enumerate() {
            let id = row.get("design_id").unwrap().as_str().unwrap();
            assert_eq!(row.get("world").and_then(Tree::as_int53), Some(w as i64));
            let address = format!("{run}/{id}/{w}/0");
            let bytes = ledger
                .get_committed(TableId::Episode, address.as_bytes())
                .unwrap()
                .unwrap();
            let stored = Tree::parse(&bytes).unwrap();
            assert_eq!(stored.get("result"), Some(row));
        }
        ledger.latest_commit_seq().unwrap().as_u64()
    };
    let meter = Meter::at(&store);
    let snapshot = meter.snapshot().unwrap();
    assert_eq!(
        snapshot.get("worlds_stepped").and_then(Tree::as_int53),
        Some(30)
    );
    assert_eq!(meter.total("adhoc").unwrap().rows, 1);
    // A cached experiment does not grant permission to exceed the operator limit.
    let over = batch_call(
        &store,
        &body.replace("\"workers\":1", "\"workers\":9"),
        key,
        4,
    );
    let refusal = over.get("refusal").unwrap();
    assert_eq!(
        refusal.get("code").and_then(Tree::as_str),
        Some("FROB-REF-761")
    );
    assert_eq!(
        refusal.get("pointer").and_then(Tree::as_str),
        Some("/workers")
    );
    assert_eq!(meter.snapshot().unwrap(), snapshot);
    for workers in [4, 8] {
        let changed = body.replace("\"workers\":1", &format!("\"workers\":{workers}"));
        let replay = batch_call(&store, &changed, key, 0);
        assert_eq!(replay.get("idempotent_replay"), Some(&Tree::Bool(true)));
        assert_eq!(replay.get("result"), Some(result));
    }
    let changed_seed = body.replace("\"999\"", "\"1000\"");
    let collision = batch_call(&store, &changed_seed, key, 7);
    assert_eq!(
        collision
            .get("refusal")
            .unwrap()
            .get("code")
            .and_then(Tree::as_str),
        Some("FROB-REF-803")
    );
    assert_eq!(meter.snapshot().unwrap(), snapshot);
    assert_eq!(
        m0::open(&store)
            .unwrap()
            .latest_commit_seq()
            .unwrap()
            .as_u64(),
        sequence
    );
}

#[cfg(all(feature = "referee", feature = "planted"))]
#[test]
fn batch_cpu_quarantine_population_includes_the_failed_row() {
    // Keep environment changes in a new test process, away from parallel tests.
    if std::env::var_os("FROB_BATCH_NONFINITE_AT").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .env("FROB_BATCH_NONFINITE_AT", "7")
            .args([
                "--exact",
                "batch_cpu_quarantine_population_includes_the_failed_row",
                "--nocapture",
            ])
            .output()
            .unwrap();
        let report = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.status.success() && report.contains("1 passed"),
            "{report}"
        );
        return;
    }
    let body = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":64,"seconds":"0.002","seed":"101","workers":4}"#;
    let answer = batch_call(&batch_store(), body, "quarantine", 2);
    let rows = batch_rows(&answer);
    assert_eq!(rows.len(), 64);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.get("world").and_then(Tree::as_int53), Some(i as i64));
        let status = if i == 7 { "quarantined" } else { "completed" };
        assert_eq!(row.get("status").and_then(Tree::as_str), Some(status));
    }
    let batch = answer.get("result").unwrap().get("batch").unwrap();
    let population = batch.get("population").unwrap().as_int53().unwrap();
    assert_eq!(batch.get("quarantined").and_then(Tree::as_int53), Some(1));
    assert!(
        population != 63,
        "RC2-03 counted 63 of 64 rows after one quarantine"
    );
    assert_eq!(population, 64);
}

//! Regression tests for common controls crossing CLI, MCP-style, and RPC requests.
//! These exercise the real registry/schema/parser and RPC framing, not physics.

use frob_core::refusal::RefusalCode;
use frob_verbs::dispatch::rpc::{ClientFrame, decode_client_frame, encode_request};
use frob_verbs::dispatch::{CommonArgs, InputSchema, OnCancel, Pipeline, Request, fixture};
use frob_verbs::envelope::{Tree, embedded_registry};
use frob_verbs::registry::{
    Action, Kind, Scope, VerbEntry, lookup, lookup_input_schema, parse_arguments,
};

fn json(raw: &str) -> Tree {
    Tree::parse(raw.as_bytes()).unwrap()
}

fn pipeline_for(entry: VerbEntry, raw: &str) -> Pipeline {
    let refusals = embedded_registry().unwrap();
    let schema = InputSchema::compile_for(&entry, raw, refusals).unwrap();
    Pipeline::new(
        vec![entry],
        [(entry.name.to_owned(), schema)].into(),
        refusals.clone(),
    )
}

fn sim_pipeline() -> Pipeline {
    let entry = *lookup("sim.run").unwrap();
    // Match the CLI: compile the served schema after common-property derivation.
    let raw = lookup_input_schema(entry.name).unwrap();
    let derived = entry.input_schema_with_common_fields_json(raw).unwrap();
    pipeline_for(entry, &derived)
}

fn cli_request(extra: &[&str]) -> Request {
    let entry = lookup("sim.run").unwrap();
    let schema = json(lookup_input_schema(entry.name).unwrap());
    let mut argv = ["g1", "--tier", "referee"].map(str::to_owned).to_vec();
    argv.extend(extra.iter().map(|arg| (*arg).to_owned()));
    Request::new(
        entry.name,
        parse_arguments(&schema, &entry.common_properties(), &argv).unwrap(),
    )
}

fn rpc_round_trip(request: &Request) -> Request {
    let bytes = encode_request("7", request).unwrap();
    let ClientFrame::Request { id, request } = decode_client_frame(bytes.as_bytes()).unwrap()
    else {
        panic!("expected a request frame");
    };
    assert_eq!(id, "7");
    request
}

fn assert_invalid(pipe: &Pipeline, request: &Request, pointer: &str) {
    let validated = pipe.validate_request(request).unwrap().unwrap_err();
    let prepared = pipe.prepare(request).unwrap().unwrap_err();
    assert_eq!(validated, prepared);
    assert_eq!(prepared.refusal_code(), Some("FROB-REF-802"));
    assert_eq!(
        prepared
            .tree()
            .get("refusal")
            .unwrap()
            .get("pointer")
            .and_then(Tree::as_str),
        Some(pointer)
    );
}

#[test]
fn cli_delivery_controls_do_not_change_request_identity() {
    let pipe = sim_pipeline();
    let baseline = pipe.prepare(&cli_request(&[])).unwrap().unwrap();
    let cases: &[&[&str]] = &[
        &["--key", "first"],
        &["--key", "first", "--sync-wait-ms", "0"],
        &["--key", "first", "--sync-wait-ms", "17"],
        &["--key", "second", "--sync-wait-ms", "30000"],
        &["--on-cancel", "leave", "--estimate=false"],
        &["--on-cancel", "cancel_job"],
        &["--estimate"],
        &[
            "--key",
            "first",
            "--sync-wait-ms",
            "30000",
            "--on-cancel",
            "cancel_job",
            "--estimate",
        ],
    ];
    for flags in cases {
        let request = cli_request(flags);
        let resolved = pipe.prepare(&request).unwrap().unwrap();
        assert_eq!(resolved.digest, baseline.digest, "{flags:?}");
        assert_eq!(resolved.args, baseline.args, "{flags:?}");
        assert_eq!(
            resolved.common.idempotency_key.as_deref(),
            request.args.get("idempotency_key").and_then(Tree::as_str)
        );
        assert_eq!(
            resolved.common.sync_wait_ms,
            request.args.get("sync_wait_ms").and_then(Tree::as_int53)
        );
        assert_eq!(
            resolved.common.estimate_only,
            request
                .args
                .get("estimate_only")
                .and_then(Tree::as_bool)
                .unwrap_or(false)
        );
        assert_eq!(
            resolved.common.on_cancel,
            if request.args.get("on_cancel").and_then(Tree::as_str) == Some("cancel_job") {
                OnCancel::Cancel
            } else {
                OnCancel::Leave
            }
        );
        // These controls still reach dispatch, but never alter the admission
        // identity on flat or split requests, before or after RPC framing.
        let transport = cli_request(&[]).with_common(resolved.common.clone());
        for request in [&request, &transport] {
            let direct = pipe.prepare(request).unwrap().unwrap();
            let decoded = pipe.prepare(&rpc_round_trip(request)).unwrap().unwrap();
            assert_eq!(direct, resolved);
            assert_eq!(decoded, resolved);
        }
    }
    assert_eq!(baseline.common.sync_wait_ms, None);
    assert_eq!(baseline.common.idempotency_key, None);
    // M0 still allows missing keys; N32a-09 owns the later 805 admission refusal.
    assert!(lookup("sim.run").unwrap().needs_key());
}

#[cfg(feature = "handlers")]
#[test]
fn estimate_only_does_not_publish_an_audit_bundle() {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use frob_verbs::dispatch::{Dispatch, DispatchCx, InProcess, SessionAuth};
    use frob_verbs::handlers::handler_table;

    let scratch = std::env::var_os("BIG_SCRATCH")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let started_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = scratch.join(format!("frob-estimate-{}-{started_ns}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let input = root.join("input.json");
    let output = root.join("bundle");
    fs::write(
        &input,
        br#"{"dataset_scope":"synthetic","metadata":{"weather":"clear"}}"#,
    )
    .unwrap();

    let entry = *lookup("wm.export-audit").unwrap();
    let raw = lookup_input_schema(entry.name).unwrap();
    let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
    let runner = InProcess::new(pipeline_for(entry, &merged), handler_table())
        .with_store_path(root.join("ledger.db"));
    let request = |flag: Option<&str>| {
        let mut argv = vec![
            "nexar-1b".to_owned(),
            "--audit".to_owned(),
            input.to_str().unwrap().to_owned(),
            "--out".to_owned(),
            output.to_str().unwrap().to_owned(),
            "--key".to_owned(),
            "audit-estimate".to_owned(),
        ];
        argv.extend(flag.map(str::to_owned));
        let args = parse_arguments(&json(raw), &entry.common_properties(), &argv).unwrap();
        Request::new(entry.name, args)
    };
    let submit = |req: &Request| {
        let stream = runner.submit(&DispatchCx::new(), req).unwrap();
        let (progress, env) = stream.into_parts().unwrap();
        assert!(progress.is_empty());
        env
    };
    let flat = request(Some("--estimate"));
    let split = request(None).with_common(CommonArgs {
        estimate_only: true,
        ..Default::default()
    });
    let denied = flat
        .clone()
        .with_auth(SessionAuth::scoped("limited", ["wm:run"]));
    assert_eq!(submit(&denied).refusal_code(), Some("FROB-REF-720"));
    let invalid = Request::new(entry.name, json(r#"{"estimate_only":true}"#));
    assert_eq!(submit(&invalid).refusal_code(), Some("FROB-REF-802"));

    for req in [flat, rpc_round_trip(&split)] {
        let env = submit(&req);
        assert_eq!(env.refusal_code(), Some("FROB-REF-724"), "{}", env.as_str());
        assert_eq!(env.exit().code(), 5);
        let refusal = env.tree().get("refusal").unwrap();
        assert_eq!(
            refusal.get("pointer").and_then(Tree::as_str),
            Some("/mechanism")
        );
        assert_eq!(
            refusal.get("observed").and_then(Tree::as_str),
            Some("estimate")
        );
        assert!(env.tree().get("job").is_none());
        let cost = env.tree().get("cost").unwrap();
        for key in ["wall_ms", "cpu_core_s", "gpu_s"] {
            assert_eq!(cost.get(key).and_then(Tree::as_f64), Some(0.0));
        }
        assert!(!output.try_exists().unwrap());
    }
    // The same key and output path must remain available to the requested run.
    let env = submit(&request(Some("--estimate=false")));
    assert_eq!(env.exit().code(), 0, "{}", env.as_str());
    let audit = json(&fs::read_to_string(output.join("audit.json")).unwrap());
    assert_eq!(
        audit
            .get("metadata")
            .and_then(|m| m.get("weather"))
            .and_then(Tree::as_str),
        Some("clear")
    );
    assert!(output.join("manifest.b3").is_file());
    assert!(output.join("REPORT.md").is_file());
}

#[test]
fn cli_mcp_and_rpc_common_controls_have_one_identity() {
    let pipe = sim_pipeline();
    let common = CommonArgs {
        idempotency_key: Some("run-1".to_owned()),
        budget: Some(json(r#"{"cpu_core_s":2,"gpu_s":0.5}"#)),
        sync_wait_ms: Some(17),
        estimate_only: true,
        on_cancel: OnCancel::Cancel,
        envelope_scope: Some("gate:example".to_owned()),
    };
    let flat = cli_request(&[
        "--key",
        "run-1",
        "--budget",
        "cpu_core_s=2,gpu_s=0.5",
        "--sync-wait-ms",
        "17",
        "--estimate",
        "--on-cancel",
        "cancel_job",
        "--envelope-scope",
        "gate:example",
    ]);
    let duplicated = flat.clone().with_common(common.clone());
    let transport = cli_request(&[]).with_common(common.clone());
    let expected = pipe.prepare(&flat).unwrap().unwrap();
    assert_eq!(expected.common, common);
    for request in [flat, duplicated, transport] {
        let direct = pipe.prepare(&request).unwrap().unwrap();
        let decoded = pipe.prepare(&rpc_round_trip(&request)).unwrap().unwrap();
        assert_eq!(direct, decoded);
        assert_eq!(direct.digest, expected.digest);
        assert_eq!(direct.args, expected.args);
        assert_eq!(direct.common, expected.common);
    }
    for name in [
        "idempotency_key",
        "budget",
        "sync_wait_ms",
        "estimate_only",
        "on_cancel",
        "envelope_scope",
    ] {
        assert!(expected.args.get(name).is_none(), "{name}");
    }
}

#[test]
fn semantic_controls_still_change_request_identity() {
    let pipe = sim_pipeline();
    let baseline = pipe.prepare(&cli_request(&[])).unwrap().unwrap().digest;
    for common in [
        CommonArgs {
            budget: Some(json(r#"{"cpu_core_s":2}"#)),
            ..Default::default()
        },
        CommonArgs {
            envelope_scope: Some("campaign:example".to_owned()),
            ..Default::default()
        },
    ] {
        let request = cli_request(&[]).with_common(common);
        assert_ne!(pipe.prepare(&request).unwrap().unwrap().digest, baseline);
        assert_ne!(
            pipe.prepare(&rpc_round_trip(&request))
                .unwrap()
                .unwrap()
                .digest,
            baseline
        );
    }
}

#[test]
fn conflicting_common_controls_are_refused_before_resolution() {
    let cases = [
        (
            "idempotency_key",
            json(r#""flat""#),
            CommonArgs {
                idempotency_key: Some("transport".to_owned()),
                ..Default::default()
            },
        ),
        (
            "budget",
            json(r#"{"cpu_core_s":1}"#),
            CommonArgs {
                budget: Some(json(r#"{"cpu_core_s":2}"#)),
                ..Default::default()
            },
        ),
        (
            "sync_wait_ms",
            json("17"),
            CommonArgs {
                sync_wait_ms: Some(18),
                ..Default::default()
            },
        ),
        (
            "estimate_only",
            Tree::Bool(false),
            CommonArgs {
                estimate_only: true,
                ..Default::default()
            },
        ),
        (
            "on_cancel",
            json(r#""leave""#),
            CommonArgs {
                on_cancel: OnCancel::Cancel,
                ..Default::default()
            },
        ),
        (
            "envelope_scope",
            json(r#""gate:flat""#),
            CommonArgs {
                envelope_scope: Some("gate:transport".to_owned()),
                ..Default::default()
            },
        ),
    ];
    let pipe = sim_pipeline();
    for (name, value, common) in cases {
        let mut arguments = cli_request(&[]).args.as_object().unwrap().to_vec();
        arguments.push((name.to_owned(), value));
        let request = Request::new("sim.run", Tree::Obj(arguments)).with_common(common);
        assert_invalid(&pipe, &request, &format!("/{name}"));
    }
}

#[test]
fn transport_controls_receive_full_schema_validation() {
    let pipe = sim_pipeline();
    let cases = [
        (
            CommonArgs {
                idempotency_key: Some(String::new()),
                ..Default::default()
            },
            "/idempotency_key",
        ),
        (
            CommonArgs {
                budget: Some(json(r#""invalid""#)),
                ..Default::default()
            },
            "/budget",
        ),
        (
            CommonArgs {
                budget: Some(json(r#"{"cpu_core_s":-1}"#)),
                ..Default::default()
            },
            "/budget/cpu_core_s",
        ),
        (
            CommonArgs {
                sync_wait_ms: Some(-1),
                ..Default::default()
            },
            "/sync_wait_ms",
        ),
        (
            CommonArgs {
                sync_wait_ms: Some(30_001),
                ..Default::default()
            },
            "/sync_wait_ms",
        ),
        (
            CommonArgs {
                envelope_scope: Some("adhoc".to_owned()),
                ..Default::default()
            },
            "/envelope_scope",
        ),
    ];
    for (common, pointer) in cases {
        assert_invalid(&pipe, &cli_request(&[]).with_common(common), pointer);
    }
    assert_invalid(&pipe, &cli_request(&["--key="]), "/idempotency_key");
}

#[test]
fn common_controls_respect_verb_and_action_applicability() {
    // Synthetic multi-action registry data; the derivation and pipeline are real.
    let raw = r#"{"type":"object","properties":{},"additionalProperties":true}"#;
    let doctor = *lookup("doctor").unwrap();
    let plain = pipeline_for(doctor, raw);
    let budget = CommonArgs {
        budget: Some(json(r#"{"cpu_core_s":2}"#)),
        ..Default::default()
    };
    assert_invalid(
        &plain,
        &Request::new(doctor.name, json("{}")).with_common(budget.clone()),
        "/budget",
    );

    let mut entry = doctor;
    entry.actions = &[Action {
        name: "run",
        kind: Kind::Run,
        capabilities: &[Scope("sim:run")],
        paginated: false,
        destructive: false,
    }];
    let pipe = pipeline_for(entry, raw);
    assert_invalid(
        &pipe,
        &Request::new(entry.name, json("{}")).with_common(budget.clone()),
        "/budget",
    );
    let allowed = Request::new(entry.name, json(r#"{"action":"run"}"#)).with_common(budget.clone());
    let resolved = pipe.prepare(&allowed).unwrap().unwrap();
    assert_eq!(resolved.kind, Kind::Run);
    assert_eq!(resolved.common.budget, budget.budget);
}

#[test]
fn forbidden_transport_keys_precede_schema_errors() {
    // Synthetic forbidden-key registration, using the same rule as the existing
    // export.packet dispatch fixture. The invalid budget and unknown argument
    // would otherwise produce 802.
    let mut entry = *lookup("sim.run").unwrap();
    entry.refusals = &[RefusalCode::FrobRef801];
    let raw = r#"{
        "type":"object",
        "properties":{},
        "additionalProperties":false,
        "forbidden_keys":{"FROB-REF-801":["released"]}
    }"#;
    let pipe = pipeline_for(entry, raw);
    let request = Request::new(entry.name, json(r#"{"unknown":true}"#)).with_common(CommonArgs {
        budget: Some(json(r#"{"released":true}"#)),
        ..Default::default()
    });
    for envelope in [
        pipe.validate_request(&request).unwrap().unwrap_err(),
        pipe.prepare(&request).unwrap().unwrap_err(),
    ] {
        assert_eq!(envelope.refusal_code(), Some("FROB-REF-801"));
        assert_eq!(
            envelope
                .tree()
                .get("refusal")
                .unwrap()
                .get("pointer")
                .and_then(Tree::as_str),
            Some("/budget/released")
        );
    }
}

#[test]
fn expected_parent_remains_a_semantic_argument() {
    let pipe = fixture::synthetic_pipeline();
    let request = |parent: &str| {
        let mut arguments = json(r#"{"design":"quad-a","param":"knee.ratio","value":1.9}"#)
            .as_object()
            .unwrap()
            .to_vec();
        arguments.push(("expected_parent".to_owned(), Tree::Str(parent.to_owned())));
        Request::new("design.edit", Tree::Obj(arguments)).with_common(CommonArgs {
            idempotency_key: Some("edit-1".to_owned()),
            ..Default::default()
        })
    };
    let first = pipe.prepare(&request("d:first")).unwrap().unwrap();
    let second = pipe.prepare(&request("d:second")).unwrap().unwrap();
    assert_eq!(
        first.args.get("expected_parent").and_then(Tree::as_str),
        Some("d:first")
    );
    assert_ne!(first.digest, second.digest);
}

#[test]
fn session_budget_remains_a_subsystem_argument() {
    // session.open owns a budget allocation, distinct from a run's per-call cap.
    let entry = *lookup("session.open").unwrap();
    let raw = lookup_input_schema(entry.name).unwrap();
    let schema = json(raw);
    let argv = [
        "--budget",
        "gpu_s=600,cpu_core_s=7200",
        "--key",
        "session-1",
    ]
    .map(str::to_owned);
    let args = parse_arguments(&schema, &entry.common_properties(), &argv).unwrap();
    let pipe = pipeline_for(entry, raw);
    let flat = Request::new(entry.name, args);
    let allocation = flat.args.get("budget").unwrap().clone();
    let legacy_cli = flat.clone().with_common(CommonArgs {
        idempotency_key: Some("session-1".to_owned()),
        budget: Some(allocation.clone()),
        ..Default::default()
    });
    let expected = pipe.prepare(&flat).unwrap().unwrap();
    assert!(expected.args.get("budget").unwrap().same_value(&allocation));
    assert!(expected.common.budget.is_none());
    assert_eq!(
        expected.common.idempotency_key.as_deref(),
        Some("session-1")
    );

    for request in [flat.clone(), legacy_cli] {
        for request in [request.clone(), rpc_round_trip(&request)] {
            let resolved = pipe.prepare(&request).unwrap().unwrap();
            assert_eq!(resolved.digest, expected.digest);
            assert!(resolved.args.same_value(&expected.args));
            assert_eq!(resolved.common, expected.common);
        }
    }

    let changed = Request::new(
        entry.name,
        json(r#"{"budget":{"gpu_s":601,"cpu_core_s":7200},"idempotency_key":"session-1"}"#),
    );
    assert_ne!(
        pipe.prepare(&changed).unwrap().unwrap().digest,
        expected.digest
    );

    // A transport-only compute cap must not be reinterpreted as a new session
    // allocation. Only an equal legacy copy of an explicit subsystem input is valid.
    assert_invalid(
        &pipe,
        &Request::new(entry.name, json("{}")).with_common(CommonArgs {
            budget: Some(allocation),
            ..Default::default()
        }),
        "/budget",
    );
    assert_invalid(
        &pipe,
        &flat.with_common(CommonArgs {
            budget: Some(json(r#"{"gpu_s":601,"cpu_core_s":7200}"#)),
            ..Default::default()
        }),
        "/budget",
    );
    // Retain the session schema's integer allocation constraint.
    assert_invalid(
        &pipe,
        &Request::new(entry.name, json(r#"{"budget":{"gpu_s":0.5}}"#)),
        "/budget/gpu_s",
    );
}

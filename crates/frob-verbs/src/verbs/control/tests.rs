use super::*;
use crate::dispatch::{CommonArgs, InputSchema, Pipeline, Request};
use crate::envelope::{Outcome, Schema, embedded_registry};
use crate::handlers::sim_run::stack_guard::{num, object, text};
use crate::registry::{lookup, lookup_schema};
use frob_chronicle::m0::{self, TableId};
use std::path::PathBuf;

fn request(verb: &str, args: Tree, key: Option<&str>) -> ResolvedRequest {
    let entry = lookup(verb).unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [(verb.to_owned(), schema)].into(),
        refusals.clone(),
    );
    let req = Request::new(verb, args).with_common(CommonArgs {
        idempotency_key: key.map(str::to_owned),
        ..Default::default()
    });
    pipeline.prepare(&req).unwrap().unwrap()
}

fn evaluate(name: &str, worlds: u32, seed: u64, key: &str) -> ResolvedRequest {
    let f = Fixture::load(name).unwrap();
    request(
        "eval.run",
        object([
            ("design", text(f.design())),
            ("controller", text(name)),
            ("task", text(f.task())),
            ("worlds", num(worlds)),
            ("run_seed", text(seed)),
        ]),
        Some(key),
    )
}

fn store() -> PathBuf {
    let trace = m0::new_trace(m0::unix_ms()).unwrap();
    std::env::temp_dir()
        .join(format!("frob-control-{trace}"))
        .join("ledger.db")
}

fn checked(verb: &str, response: Envelope) -> Tree {
    let wire = Tree::parse(response.to_canonical().unwrap().as_bytes()).unwrap();
    let evidence = wire.get("evidence").unwrap();
    assert_eq!(
        evidence.get("origin"),
        Some(&Tree::Arr(vec![text("synthetic")]))
    );
    assert_eq!(evidence.get("reality"), Some(&text("no-claim")));
    let result = match response.outcome() {
        Outcome::Completed { result, .. } => Some(result),
        _ => None,
    };
    let body = result.expect("fixture did not complete").tree();
    let schema = lookup_schema(&format!("frob.{verb}.out/1")).unwrap();
    Schema::compile(Tree::parse(schema.as_bytes()).unwrap())
        .unwrap()
        .validate(body)
        .unwrap();
    body.clone()
}

fn field<'a>(t: &'a Tree, k: &str) -> &'a str {
    t.get(k).unwrap().as_str().unwrap()
}

#[test]
fn in_law_manifest_and_world_order_are_bound_to_physical_evaluations() {
    let path = store();
    let cx = DispatchCx::new();
    let run = |req| checked("eval.run", run::execute_at(&cx, &req, &path).unwrap());
    let a = run(evaluate("fixture:latch-tied", 256, 1, "tied"));
    let b = run(evaluate("fixture:latch-in-law", 256, 1, "shared"));
    let replay = run(evaluate("fixture:latch-in-law", 256, 1, "second"));
    assert_eq!(b, replay);
    assert_eq!(a.get("successes"), Some(&num(0)));
    assert_eq!(b.get("successes"), Some(&num(256)));
    assert_ne!(a.get("run_digest"), b.get("run_digest"));
    assert_eq!(a.get("counts").unwrap().get("violated"), Some(&num(256)));
    assert_eq!(b.get("counts").unwrap().get("satisfied"), Some(&num(256)));
    let id = field(&b, "controller_id");
    let shown = checked(
        "control.show",
        inspect(&request(
            "control.show",
            object([("controller", text(id))]),
            None,
        ))
        .unwrap(),
    );
    let mode = shown.get("equivariance").unwrap();
    assert_eq!(field(mode, "mode"), "in-law");
    assert_eq!(
        mode.get("shared_by"),
        Some(&Tree::Arr(vec![Tree::Arr(vec![
            text("latch_L"),
            text("latch_R")
        ])]))
    );
    let stream = mode.get("draw").unwrap().get("stream").unwrap();
    let ledger = m0::open(&path).unwrap();
    let records = b.get("verdicts").unwrap().as_array().unwrap();
    assert_eq!(records.len(), 256);
    for (i, verdict) in records.iter().enumerate() {
        assert_eq!(verdict.get("world"), Some(&num(i)));
        let k = format!("{}/{i}/0", field(&b, "run"));
        let row = Tree::parse(
            &ledger
                .get_committed(TableId::Episode, k.as_bytes())
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        let trace = row.get("trace").unwrap();
        assert_eq!(
            field(verdict, "trace_digest"),
            run::digest(trace).unwrap().to_hex()
        );
        let measurement = trace.get("measurement").unwrap();
        let draws = measurement.get("draws").unwrap().as_array().unwrap();
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].get("stream"), Some(stream));
        let high = draws[0].get("word").unwrap().as_int53().unwrap() >= (1_i64 << 31);
        assert_eq!(
            measurement.get("command"),
            Some(&Tree::Arr(vec![Tree::Bool(!high), Tree::Bool(high)]))
        );
    }
}

#[test]
fn fixture_keys_are_idempotent_and_distinct_from_world_seeds() {
    let path = store();
    let cx = DispatchCx::new();
    let request = |seed| evaluate("fixture:latch-in-law", 8, seed, "shared");
    let first = checked(
        "eval.run",
        run::execute_at(&cx, &request(u64::MAX), &path).unwrap(),
    );
    let replay = run::execute_at(&cx, &request(u64::MAX), &path).unwrap();
    let envelope = Tree::parse(replay.to_canonical().unwrap().as_bytes()).unwrap();
    assert_eq!(envelope.get("idempotent_replay"), Some(&Tree::Bool(true)));
    let repeat = checked("eval.run", replay);
    assert!(first.same_value(&repeat));
    assert!(
        matches!(run::execute_at(&cx,&request(1),&path),Err(HandlerFault::Refused {code,..}) if code == "FROB-REF-803")
    );
    let ledger = m0::open(&path).unwrap();
    assert_eq!(ledger.latest_commit_seq().unwrap().as_u64(), 1);
}

#[test]
fn replay_does_not_adopt_corrupt_results_or_authority() {
    let path = store();
    let cx = DispatchCx::new();
    let req = evaluate("fixture:latch-in-law", 8, 1, "integrity");
    let _ = checked("eval.run", run::execute_at(&cx, &req, &path).unwrap());
    let raw = Tree::Arr(vec![
        text(&req.principal),
        text("eval.run"),
        text("integrity"),
    ]);
    let key = format!("eval.run/key/{}", run::digest(&raw).unwrap());
    let pristine = m0::open(&path)
        .unwrap()
        .get_committed(TableId::Meta, key.as_bytes())
        .unwrap()
        .unwrap();
    let row = std::str::from_utf8(&pristine).unwrap();
    for (field, replacement, reason) in [
        (
            r#""execution_authorized":false"#,
            r#""execution_authorized":true"#,
            "authorization",
        ),
        (r#""successes":8"#, r#""successes":7"#, "corrupt"),
    ] {
        let changed = row.replace(field, replacement);
        assert_ne!(changed, row);
        {
            let mut ledger = m0::open(&path).unwrap();
            let mut txn = ledger.begin().unwrap();
            txn.put(TableId::Meta, key.as_bytes(), changed.as_bytes())
                .unwrap();
            txn.commit().unwrap();
        }
        assert!(
            matches!(run::execute_at(&cx,&req,&path), Err(HandlerFault::Unmapped(message)) if message.contains(reason))
        );
    }
}

#[test]
fn same_world_strip_comparison_and_single_simulation_replay() {
    let path = store();
    let cx = DispatchCx::new();
    let mut scores = Vec::new();
    for name in ["fixture:patch-terrain", "fixture:patch-mech-tied"] {
        let f = Fixture::load(name).unwrap();
        let receipt = checked(
            "eval.run",
            run::execute_at(&cx, &evaluate(name, 8, 73, name), &path).unwrap(),
        );
        let verdicts = receipt.get("verdicts").unwrap().as_array().unwrap();
        assert_eq!(verdicts.len(), 8);
        scores.push(
            verdicts
                .iter()
                .map(|v| v.get("return").unwrap().as_f64().unwrap())
                .sum::<f64>(),
        );
        let once = |key: &str| {
            let req = request(
                "sim.run",
                object([
                    ("design", text(f.design())),
                    ("controller", text(f.identity())),
                    ("task", text(f.task())),
                    ("tier", text("referee")),
                    ("seed", text(73)),
                ]),
                Some(key),
            );
            checked("sim.run", run::execute_at(&cx, &req, &path).unwrap())
        };
        let a = once(&format!("first-{name}"));
        let b = once(&format!("second-{name}"));
        assert_eq!(a.get("verdict"), Some(&verdicts[0]));
        assert_eq!(a.get("steps"), Some(&num(100)));
        assert_eq!(a.get("final_state_digest"), b.get("final_state_digest"));
        assert_ne!(a.get("trace"), b.get("trace"));
        assert_eq!(b.get("reproduced"), Some(&Tree::Bool(true)));
    }
    assert!(scores[0] > scores[1]);
}

#[test]
fn a_fixture_cannot_silently_discard_the_requested_floor() {
    let path = store();
    for scene in ["flat", "flat:0.4"] {
        let req = request(
            "sim.run",
            object([
                ("design", text("two-latch")),
                ("controller", text("fixture:latch-in-law")),
                ("task", text("two-latch")),
                ("tier", text("referee")),
                ("scene", text(scene)),
            ]),
            Some("floor"),
        );
        let Err(HandlerFault::Refused { code, fields }) =
            run::execute_at(&DispatchCx::new(), &req, &path)
        else {
            panic!("controller fixture accepted {scene}");
        };
        assert_eq!(code, "FROB-REF-802");
        assert_eq!(fields.pointer, "/scene");
        assert_eq!(fields.observed, scene);
        assert!(fields.required.contains("omit --scene"));
        assert!(!path.exists());
    }
}

#[test]
fn a_fixture_refuses_pose_overrides_before_binding_or_replaying_a_key() {
    let cx = DispatchCx::new();
    for (name, steps) in [("fixture:latch-in-law", 1), ("fixture:patch-terrain", 100)] {
        let f = Fixture::load(name).unwrap();
        let path = store();
        let simulate = |controller: &str, hold: Option<&str>| {
            let mut args = vec![
                ("design".into(), text(f.design())),
                ("controller".into(), text(controller)),
                ("task".into(), text(f.task())),
                ("tier".into(), text("referee")),
            ];
            if let Some(pose) = hold {
                args.push(("hold".into(), text(pose)));
            }
            let req = request("sim.run", Tree::Obj(args), Some("fixture-pose"));
            run::execute_at(&cx, &req, &path)
        };
        let refuse = |controller: &str, pose: &str| {
            let Err(HandlerFault::Refused { code, fields }) = simulate(controller, Some(pose))
            else {
                panic!("{controller} silently discarded {pose}");
            };
            assert_eq!(code, "FROB-REF-802");
            assert_eq!(fields.pointer, "/hold");
            assert_eq!(fields.observed, pose);
            assert!(fields.required.contains("omit --hold"));
        };
        refuse(name, "home");
        refuse(&f.identity(), "hip=0.1");
        assert!(!path.exists());

        let first = checked("sim.run", simulate(name, None).unwrap());
        assert_eq!(first.get("steps"), Some(&num(steps)));
        assert_eq!(first.get("controller_id"), Some(&text(f.identity())));
        let verdict = first.get("verdict").unwrap();
        assert_eq!(field(verdict, "schema"), "frob.verdict/1");
        refuse(name, "home");
        let replay = simulate(name, None).unwrap();
        let wire = Tree::parse(replay.to_canonical().unwrap().as_bytes()).unwrap();
        assert_eq!(wire.get("idempotent_replay"), Some(&Tree::Bool(true)));
        assert!(first.same_value(&checked("sim.run", replay)));
        let ledger = m0::open(&path).unwrap();
        assert_eq!(ledger.latest_commit_seq().unwrap().as_u64(), 1);
    }
}

#[test]
fn unregistered_law_wrong_task_and_partial_horizon_fail_before_execution() {
    let path = store();
    let cx = DispatchCx::new();
    for (name, task, cap) in [
        ("fixture:unknown", "two-latch", "1"),
        ("fixture:latch-in-law", "slippery-strip", "1"),
        ("fixture:latch-in-law", "two-latch", "1/480"),
    ] {
        let req = request(
            "sim.run",
            object([
                ("design", text("two-latch")),
                ("controller", text(name)),
                ("task", text(task)),
                ("tier", text("referee")),
                ("seconds", text(cap)),
            ]),
            Some("refusal"),
        );
        assert!(
            matches!(run::execute_at(&cx,&req,&path), Err(HandlerFault::Refused {code,..}) if code == "FROB-REF-802")
        );
        assert!(!path.exists());
    }
}

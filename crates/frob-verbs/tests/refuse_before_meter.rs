#![forbid(unsafe_code)]
#![allow(clippy::result_large_err)]
#![cfg(feature = "handlers")]

//! Regression, negative-control, and admission-ordering tests for `[RC2-47]`:
//! a refused run leaves nothing behind because arguments (and idempotent replays)
//! are checked before the envelope meter opens or reserves a ledger.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::refusal::{Repair, RetryPolicy};
use frob_verbs::dispatch::{
    CheckedHandler, CommonArgs, Dispatch, DispatchCx, HandlerContext, HandlerTable, InProcess,
    InputSchema, Pipeline, Preflight, Request, SessionBudget,
};
use frob_verbs::envelope::{
    Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree, embedded_registry,
};
use frob_verbs::handlers::handler_table;
use frob_verbs::registry::{Kind, VERBS, VerbEntry, lookup, lookup_input_schema};
use frob_verbs::weights_harness::{INTERIM_GAUNTLET_VALUE, with_weights_gauntlet_env_override};

fn empty_store_dir(tag: &str) -> (PathBuf, PathBuf) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "frob-rc247-{tag}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch store dir");
    let store = dir.join("ledger.db");
    (dir, store)
}

fn dir_is_empty(dir: &Path) -> bool {
    fs::read_dir(dir)
        .expect("read scratch store dir")
        .next()
        .is_none()
}

fn full_pipeline() -> Pipeline {
    let registry = embedded_registry().expect("embedded refusal registry");
    let mut schemas = BTreeMap::new();
    for entry in &VERBS {
        if let Some(raw) = lookup_input_schema(entry.name) {
            let merged = entry
                .input_schema_with_common_fields_json(raw)
                .expect("merge common properties");
            schemas.insert(
                entry.name.to_owned(),
                InputSchema::compile_for(entry, &merged, registry).expect("compile schema"),
            );
        }
    }
    Pipeline::new(VERBS.to_vec(), schemas, registry.clone())
}

/// Build a schema-valid request for `entry` whose semantic argument is refused by its handler.
///
/// The verb list comes from `VERBS` + `handler_table()`, and any newly linked `Kind::Run` verb
/// automatically falls back to deriving a schema-valid bad-path request from its schema's
/// `examples[0]` so new run verbs are covered without editing this test.
fn bad_request_for(entry: &VerbEntry) -> Request {
    let raw = lookup_input_schema(entry.name).expect("registered verb has input schema");
    let schema = Tree::parse(raw.as_bytes()).expect("parse input schema");
    let mut args = schema
        .get("examples")
        .and_then(Tree::as_array)
        .and_then(|arr| arr.first())
        .cloned()
        .unwrap_or_else(|| Tree::Obj(Vec::new()));

    let set_field = |tree: &mut Tree, key: &str, value: Tree| {
        if let Tree::Obj(members) = tree {
            if let Some((_, slot)) = members.iter_mut().find(|(k, _)| k == key) {
                *slot = value;
            } else {
                members.push((key.to_owned(), value));
            }
        }
    };

    match entry.name {
        "sim.run" => {
            set_field(&mut args, "design", Tree::Str("g1".to_owned()));
            set_field(&mut args, "tier", Tree::Str("gpu-cuda".to_owned()));
        }
        "sim.replay" => {
            args = Tree::Obj(vec![
                ("run".to_owned(), Tree::Str(format!("r:{}", "0".repeat(64)))),
                ("world".to_owned(), Tree::Num("0".to_owned())),
            ]);
        }
        "telemetry.energy" => {
            let absent = Tree::Str(format!("r:{}", "0".repeat(64)));
            set_field(&mut args, "run", absent);
        }
        "run.show" => {
            let absent = Tree::Str(format!("cell:{}", "0".repeat(64)));
            set_field(&mut args, "run", absent);
        }
        "eval.run" => {
            set_field(
                &mut args,
                "controller",
                Tree::Str("fixture:rc2-47-unknown".to_owned()),
            );
            set_field(&mut args, "worlds", Tree::Num("1".to_owned()));
        }
        "task.new" => {
            let sharp = Tree::Str("lip=0mm".to_owned());
            set_field(&mut args, "set", Tree::Arr(vec![sharp]));
        }
        "task.check" => {
            let missing = "nonexistent/rc2-47-missing-input.ftask";
            set_field(&mut args, "task", Tree::Str(missing.to_owned()));
        }
        "scene.gen" => {
            let sharp = Tree::Str("nosing_radius=0mm".to_owned());
            set_field(&mut args, "set", Tree::Arr(vec![sharp]));
        }
        "control.synth" => {
            let missing = "/nonexistent/rc2-47-missing-input.fbot";
            set_field(&mut args, "design", Tree::Str(missing.to_owned()));
        }
        "eval.compare" => {
            set_field(
                &mut args,
                "candidate",
                Tree::Str("/nonexistent/rc2-47-missing-input.xml".to_owned()),
            );
            set_field(&mut args, "worlds", Tree::Num("1".to_owned()));
        }
        "eval.rank-agreement" => {
            args = Tree::Obj(vec![(
                "fixture".to_owned(),
                Tree::Str("rc2-47-unknown-fixture".to_owned()),
            )]);
        }
        "train.start" => {
            set_field(&mut args, "design", Tree::Str("quad-a".to_owned()));
            set_field(&mut args, "task", Tree::Str("flat-velocity".to_owned()));
            set_field(&mut args, "dry_run", Tree::Bool(false));
            if let Tree::Obj(members) = &mut args {
                members.retain(|(k, _)| !matches!(k.as_str(), "tying" | "group" | "network"));
            }
        }
        "wm.audit-physics" => {
            set_field(
                &mut args,
                "clips",
                Tree::Str("/nonexistent/rc2-47-bad-suite.toml".to_owned()),
            );
        }
        _ => {
            // Rewrite file/path-like arguments to a guaranteed-missing path while preserving
            // full schema validity so the request passes pipeline steps 1–5 and reaches preflight.
            let missing = "/nonexistent/rc2-47-missing-input";
            let mut mutated = false;
            if let Tree::Obj(members) = &mut args {
                for (k, v) in members.iter_mut() {
                    if matches!(
                        k.as_str(),
                        "mission"
                            | "weight"
                            | "spec"
                            | "strata"
                            | "stack"
                            | "suite"
                            | "clip"
                            | "clips"
                            | "cache"
                            | "perturbations"
                            | "head"
                            | "audit"
                            | "set"
                            | "plan"
                            | "frames"
                            | "families"
                            | "camera"
                            | "path"
                            | "file"
                    ) && v.as_str().is_some()
                    {
                        *v = Tree::Str(missing.to_owned());
                        mutated = true;
                    }
                }
            }
            assert!(
                mutated,
                "verb `{}` needs a schema-valid bad-argument mutation in refuse_before_meter.rs",
                entry.name
            );
        }
    }

    Request::new(entry.name, args).with_common(CommonArgs {
        idempotency_key: Some(format!("rc2-47-bad-{}", entry.name)),
        ..Default::default()
    })
}

fn check_every_linked_run_verb(reserve_before_check: bool) -> Vec<(String, bool)> {
    let mut results = Vec::new();
    // Run under interim weights harness so conditionally registered `weights.eval` is also covered.
    with_weights_gauntlet_env_override(Some(Some(INTERIM_GAUNTLET_VALUE)), || {
        let table = handler_table();
        let linked_runs: Vec<&VerbEntry> = VERBS
            .iter()
            .filter(|e| e.kind == Kind::Run && table.contains(e.name))
            .collect();
        assert!(
            !linked_runs.is_empty(),
            "registry must contain at least one linked run verb"
        );
        let pipeline = full_pipeline();
        for entry in linked_runs {
            let req = bad_request_for(entry);
            // Prove the request passes pipeline steps 1–5 (schema validation) and truly reaches
            // Step 7 (`execute_local` -> preflight), rather than stopping in step 2.
            assert!(
                pipeline.prepare(&req).expect("pipeline prepare ok").is_ok(),
                "bad request for `{}` must be schema-valid so it reaches handler preflight",
                entry.name
            );

            let (dir, store) = empty_store_dir(entry.name);
            let runner = InProcess::new(full_pipeline(), handler_table()).with_store_path(&store);
            #[cfg(feature = "meter")]
            let runner = runner.with_reserve_before_check(reserve_before_check);
            #[cfg(not(feature = "meter"))]
            let _ = reserve_before_check;

            let (_progress, env) = runner
                .submit(&DispatchCx::new(), &req)
                .expect("dispatch submit ok")
                .into_parts()
                .expect("terminal envelope");
            assert!(
                env.refusal_code().is_some(),
                "verb `{}` must refuse its bad argument, got: {}",
                entry.name,
                env.as_str()
            );
            let clean = !store.exists() && dir_is_empty(&dir);
            results.push((entry.name.to_owned(), clean));
        }
    });
    results
}

#[test]
fn every_linked_run_verb_refusal_leaves_store_directory_empty() {
    let results = check_every_linked_run_verb(false);
    for (verb, clean) in &results {
        assert!(
            *clean,
            "refused run verb `{verb}` must leave FROB_STORE directory completely empty"
        );
    }

    // Also verify additional sim.run refusal paths (seconds, worlds, path jail, scene conflict)
    // and control.symmetry landing event refusals (bad task & insufficient step budget).
    let sim_cases = [
        r#"{"design":"g1","tier":"referee","seconds":"0.01"}"#,
        r#"{"design":"g1","tier":"referee","worlds":2}"#,
        r#"{"design":"../outside.xml","tier":"referee"}"#,
        r#"{"design":"quadruped-12","tier":"referee","scene":"flat"}"#,
        r#"{"design":"g1","tier":"batch-cpu","workers":9}"#,
        r#"{"designs":["g1","quadruped-12"],"tier":"batch-cpu","scene":"flat"}"#,
        r#"{"design":"g1","tier":"batch-cpu","task":"../outside.ftask"}"#,
        r#"{"design":"g1","tier":"batch-cpu","seconds":"0.0001"}"#,
        r#"{"design":"g1","tier":"batch-cpu","worlds":9007199254740991}"#,
    ];
    for (idx, body) in sim_cases.iter().enumerate() {
        let (dir, store) = empty_store_dir(&format!("sim-case-{idx}"));
        let runner = InProcess::new(full_pipeline(), handler_table()).with_store_path(&store);
        let req = Request::new("sim.run", Tree::parse(body.as_bytes()).unwrap()).with_common(
            CommonArgs {
                idempotency_key: Some(format!("rc2-47-sim-{idx}")),
                ..Default::default()
            },
        );
        assert!(
            runner.pipeline().prepare(&req).unwrap().is_ok(),
            "sim case {body} must pass schema validation"
        );
        let (_, env) = runner
            .submit(&DispatchCx::new(), &req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert!(env.refusal_code().is_some(), "{body} -> {}", env.as_str());
        assert!(
            !store.exists() && dir_is_empty(&dir),
            "sim.run refusal {body} must leave FROB_STORE directory empty"
        );
    }

    #[cfg(feature = "referee")]
    {
        for (idx, body, expected_code) in [
            (
                0,
                r#"{"design":"quad-odd-soles","task":"not-a-task","events":"landing"}"#,
                "FROB-REF-802",
            ),
            (
                1,
                r#"{"design":"quad-odd-soles","task":"drop-landing","events":"landing","budget":{"steps":255}}"#,
                "FROB-REF-701",
            ),
        ] {
            let (dir, store) = empty_store_dir(&format!("sym-case-{idx}"));
            let runner = InProcess::new(full_pipeline(), handler_table()).with_store_path(&store);
            let req = Request::new("control.symmetry", Tree::parse(body.as_bytes()).unwrap());
            let (_, env) = runner
                .submit(&DispatchCx::new(), &req)
                .unwrap()
                .into_parts()
                .unwrap();
            assert_eq!(env.refusal_code(), Some(expected_code), "{}", env.as_str());
            assert!(
                !store.exists() && dir_is_empty(&dir),
                "control.symmetry refusal {body} must leave FROB_STORE directory empty"
            );
        }
    }
}

#[cfg(feature = "meter")]
#[test]
fn negative_control_reserve_before_check_fails_empty_store_invariant() {
    // Reversing the order back to reserve-before-check MUST leave a ledger behind for every
    // linked run verb, proving the positive test genuinely guards the ordering invariant.
    let results = check_every_linked_run_verb(true);
    assert!(!results.is_empty());
    for (verb, clean) in &results {
        assert!(
            !*clean,
            "negative control failed: reserve-before-check unexpectedly left store empty for `{verb}`"
        );
    }
}

fn synthetic_ok_envelope(verb: &str) -> Envelope {
    let claims = ClaimProduct::estimated(
        ClaimKind::KnownAnswer,
        InputRef::new(hash_blob(b"rc2-47"), "/result"),
        Scope::default(),
        TierMeet::Referee,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence = EvidenceBlock::from_claim_product(&claims, "m:rc2-47").unwrap();
    let body = JsonBody::from_json(br#"{"status":"ok"}"#).unwrap();
    Envelope::completed(verb, body, evidence, Cost::ZERO).unwrap()
}

fn sim_only_pipeline(budget: Option<SessionBudget>) -> Pipeline {
    let entry = *lookup("sim.run").expect("sim.run in registry");
    let refusals = embedded_registry().expect("refusals");
    let raw = lookup_input_schema(entry.name).expect("sim.run schema");
    let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(&entry, &merged, refusals).unwrap();
    let pipe = Pipeline::new(
        vec![entry],
        [(entry.name.to_owned(), schema)].into(),
        refusals.clone(),
    );
    match budget {
        Some(b) => pipe.with_budget(Arc::new(std::sync::Mutex::new(b))),
        None => pipe,
    }
}

#[test]
fn call_counting_handler_and_meter_reservation_ordering() {
    let preflight_calls = Arc::new(AtomicUsize::new(0));
    let run_calls = Arc::new(AtomicUsize::new(0));
    let saw_pending_reservation_before_step = Arc::new(AtomicUsize::new(0));

    let make_table = |pf: Arc<AtomicUsize>,
                      rc: Arc<AtomicUsize>,
                      saw_res: Arc<AtomicUsize>|
     -> HandlerTable {
        let mut table = HandlerTable::new();
        table.register(
            "sim.run",
            Arc::new(CheckedHandler(
                move |req: &frob_verbs::dispatch::ResolvedRequest, _ctx: &HandlerContext<'_>| {
                    pf.fetch_add(1, Ordering::SeqCst);
                    if req.args.get("design").and_then(Tree::as_str) == Some("reject-in-preflight")
                    {
                        return Err(HandlerFault::Refused {
                            code: "FROB-REF-802".to_owned(),
                            fields: RefusalFields {
                                message: "rejected in preflight".to_owned(),
                                pointer: "/design".to_owned(),
                                observed: "reject-in-preflight".to_owned(),
                                required: "g1".to_owned(),
                                unit: String::new(),
                                detail: None,
                                affected_claims: Vec::new(),
                                retry: RetryPolicy::AfterChange,
                                repairs: vec![Repair::new("Use g1")],
                            },
                        });
                    }
                    let rc = Arc::clone(&rc);
                    let saw_res = Arc::clone(&saw_res);
                    Ok(Preflight::Prepared(Box::new(
                        move |_cx, _req, ctx, _sink| {
                            rc.fetch_add(1, Ordering::SeqCst);
                            #[cfg(feature = "meter")]
                            {
                                let meter = ctx.meter();
                                assert!(
                                    meter.path().exists(),
                                    "admitted run must have created the meter ledger before its first step"
                                );
                                let ledger =
                                    frob_chronicle::m0::open(meter.path()).expect("open meter");
                                let raw = ledger
                                    .get_committed(
                                        frob_chronicle::m0::TableId::Meta,
                                        b"envelope_meter/1/index",
                                    )
                                    .expect("read index")
                                    .expect("pending reservation row must exist before first step");
                                let index = Tree::parse(&raw).expect("parse meter index");
                                let pending = index
                                    .get("pending")
                                    .and_then(Tree::as_array)
                                    .expect("pending array");
                                assert_eq!(
                                    pending.len(),
                                    1,
                                    "exactly one active reservation must be recorded before step 1"
                                );
                                saw_res.fetch_add(1, Ordering::SeqCst);
                            }
                            #[cfg(not(feature = "meter"))]
                            let _ = (ctx, &saw_res);
                            Ok(synthetic_ok_envelope("sim.run"))
                        },
                    )))
                },
            )),
        );
        table
    };

    // 1. Check refuses -> handler body sees 0 calls, meter store is never created.
    {
        let (dir, store) = empty_store_dir("count-check-refuses");
        let runner = InProcess::new(
            sim_only_pipeline(None),
            make_table(
                Arc::clone(&preflight_calls),
                Arc::clone(&run_calls),
                Arc::clone(&saw_pending_reservation_before_step),
            ),
        )
        .with_store_path(&store);
        let req = Request::new(
            "sim.run",
            Tree::parse(br#"{"design":"reject-in-preflight","tier":"referee"}"#).unwrap(),
        );
        let (_, env) = runner
            .submit(&DispatchCx::new(), &req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(env.refusal_code(), Some("FROB-REF-802"));
        assert_eq!(preflight_calls.load(Ordering::SeqCst), 1);
        assert_eq!(run_calls.load(Ordering::SeqCst), 0);
        assert!(!store.exists() && dir_is_empty(&dir));
    }

    // 2. Meter refuses (zero remaining session device_seconds) -> handler body sees 0 calls.
    #[cfg(feature = "meter")]
    {
        let (_dir, store) = empty_store_dir("count-meter-refuses");
        let exhausted = SessionBudget::new().with_unit("device_seconds", 0);
        let runner = InProcess::new(
            sim_only_pipeline(Some(exhausted)),
            make_table(
                Arc::clone(&preflight_calls),
                Arc::clone(&run_calls),
                Arc::clone(&saw_pending_reservation_before_step),
            ),
        )
        .with_store_path(&store);
        let req = Request::new(
            "sim.run",
            Tree::parse(br#"{"design":"g1","tier":"referee"}"#).unwrap(),
        );
        let (_, env) = runner
            .submit(&DispatchCx::new(), &req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(env.refusal_code(), Some("FROB-REF-701"));
        assert_eq!(preflight_calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            run_calls.load(Ordering::SeqCst),
            0,
            "handler body must see 0 calls when the envelope meter refuses"
        );
    }

    // 3. Admitted run -> reservation is durably recorded BEFORE first physical step, then settled.
    {
        let (_dir, store) = empty_store_dir("count-admitted");
        let runner = InProcess::new(
            sim_only_pipeline(None),
            make_table(
                Arc::clone(&preflight_calls),
                Arc::clone(&run_calls),
                Arc::clone(&saw_pending_reservation_before_step),
            ),
        )
        .with_store_path(&store);
        let req = Request::new(
            "sim.run",
            Tree::parse(br#"{"design":"g1","tier":"referee"}"#).unwrap(),
        );
        let (_, env) = runner
            .submit(&DispatchCx::new(), &req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(env.refusal_code(), None, "{}", env.as_str());
        assert_eq!(run_calls.load(Ordering::SeqCst), 1);
        #[cfg(feature = "meter")]
        {
            assert_eq!(
                saw_pending_reservation_before_step.load(Ordering::SeqCst),
                1
            );
            let total = frob_verbs::envelope_meter::Meter::at(&store)
                .total("adhoc")
                .expect("meter total");
            assert_eq!(total.rows, 1, "admitted run must settle one meter row");
        }
    }
}

#[cfg(feature = "referee")]
#[test]
fn idempotent_replay_and_key_conflict_do_not_reserve_or_mutate_ledger() {
    let (_dir, store) = empty_store_dir("replay-immutability");
    let runner = InProcess::new(full_pipeline(), handler_table()).with_store_path(&store);
    let cx = DispatchCx::new();

    let first_req = Request::new(
        "sim.run",
        Tree::parse(br#"{"design":"g1","tier":"referee","seconds":"1/480"}"#).unwrap(),
    )
    .with_common(CommonArgs {
        idempotency_key: Some("rc2-47-replay-key".to_owned()),
        ..Default::default()
    });
    let (_, first_env) = runner
        .submit(&cx, &first_req)
        .unwrap()
        .into_parts()
        .unwrap();
    assert_eq!(first_env.refusal_code(), None, "{}", first_env.as_str());

    let meter = frob_verbs::envelope_meter::Meter::at(&store);
    assert_eq!(meter.total("adhoc").unwrap().rows, 1);
    let seq_after_first = frob_chronicle::m0::open(&store)
        .unwrap()
        .latest_commit_seq()
        .unwrap()
        .as_u64();

    // Repeat exact same key -> idempotent replay must not open a new meter reservation.
    let (_, replay_env) = runner
        .submit(&cx, &first_req)
        .unwrap()
        .into_parts()
        .unwrap();
    assert_eq!(
        replay_env.tree().get("idempotent_replay"),
        Some(&Tree::Bool(true)),
        "{}",
        replay_env.as_str()
    );
    assert_eq!(meter.total("adhoc").unwrap().rows, 1);
    assert_eq!(
        frob_chronicle::m0::open(&store)
            .unwrap()
            .latest_commit_seq()
            .unwrap()
            .as_u64(),
        seq_after_first
    );

    // Repeat same key with different request -> FROB-REF-803 must not reserve or mutate ledger.
    let conflict_req = Request::new(
        "sim.run",
        Tree::parse(br#"{"design":"g1","tier":"referee","seconds":"2/480"}"#).unwrap(),
    )
    .with_common(CommonArgs {
        idempotency_key: Some("rc2-47-replay-key".to_owned()),
        ..Default::default()
    });
    let (_, conflict_env) = runner
        .submit(&cx, &conflict_req)
        .unwrap()
        .into_parts()
        .unwrap();
    assert_eq!(conflict_env.refusal_code(), Some("FROB-REF-803"));
    assert_eq!(meter.total("adhoc").unwrap().rows, 1);
    assert_eq!(
        frob_chronicle::m0::open(&store)
            .unwrap()
            .latest_commit_seq()
            .unwrap()
            .as_u64(),
        seq_after_first
    );
}

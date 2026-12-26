use super::*;
use crate::dispatch::{CommonArgs, InputSchema, Pipeline, Request};
use crate::envelope::{Outcome, Schema, embedded_registry};
use crate::registry::{Kind, lookup, lookup_schema};

fn request(key: &str, seconds: &str) -> ResolvedRequest {
    let entry = lookup("sim.run").unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [("sim.run".to_owned(), schema)].into(),
        refusals.clone(),
    );
    let req = Request::new(
        "sim.run",
        object([
            ("design", text("g1")),
            ("tier", text("referee")),
            ("seconds", text(seconds)),
        ]),
    )
    .with_common(CommonArgs {
        idempotency_key: Some(key.into()),
        ..Default::default()
    });
    pipeline.prepare(&req).unwrap().unwrap()
}

fn store() -> PathBuf {
    let trace = m0::new_trace(m0::unix_ms()).unwrap();
    std::env::temp_dir()
        .join(format!("frob-bd024-{trace}"))
        .join("ledger.db")
}

fn result(envelope: &Envelope) -> &Tree {
    let result = match envelope.outcome() {
        Outcome::Completed { result, .. } => Some(result),
        _ => None,
    };
    result.expect("completed envelope").tree()
}

fn field<'a>(result: &'a Tree, name: &str) -> &'a str {
    result.get(name).and_then(Tree::as_str).unwrap()
}

/// A robot scene takes `--contact-profile`; the runs that would ignore it refuse it (RC2-12).
#[test]
fn a_contact_profile_is_refused_by_the_runs_that_would_ignore_it() {
    let entry = lookup("sim.run").unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [("sim.run".to_owned(), schema)].into(),
        refusals.clone(),
    );
    let applies = |args: &[(&str, &str)]| {
        let mut members = vec![("tier".to_owned(), text("referee"))];
        members.extend(args.iter().map(|(k, v)| ((*k).to_owned(), text(v))));
        let req = Request::new("sim.run", Tree::Obj(members));
        let req = pipeline.prepare(&req).unwrap().unwrap();
        super::super::contact_profile_applies(&req).map_err(|fault| match fault {
            HandlerFault::Refused { code, fields } => (code, fields.pointer, fields.observed),
            other => panic!("not a refusal: {other:?}"),
        })
    };
    let refusal = Err((
        "FROB-REF-802".to_owned(),
        "/contact_profile".to_owned(),
        "round-pgs-noslip".to_owned(),
    ));
    let profile = ("contact_profile", "round-pgs-noslip");
    assert_eq!(applies(&[("design", "g1"), profile]), refusal, "g1 alone");
    assert_eq!(
        applies(&[
            ("design", "two-latch"),
            ("controller", "fixture:latch-in-law"),
            ("task", "two-latch"),
            profile
        ]),
        refusal,
        "a controller fixture"
    );
    assert_eq!(
        applies(&[("design", "g1"), ("scene", "flat"), profile]),
        Ok(())
    );
    assert_eq!(
        applies(&[("design", "g1"), ("hold", "home"), profile]),
        Ok(())
    );
    assert_eq!(applies(&[("design", "quadruped-12"), profile]), Ok(()));
    assert_eq!(applies(&[("design", "robot.xml"), profile]), Ok(()));
    assert_eq!(applies(&[("design", "g1")]), Ok(()), "no profile named");
}

#[test]
fn chunk_boundaries_m0() {
    assert_eq!(
        chunk_ranges(DEFAULT_STEPS).collect::<Vec<_>>(),
        [(0, 256), (256, 512), (512, 768), (768, 960)]
    );
}

#[test]
fn seconds_whole_steps() {
    for (s, expected) in [
        ("2", Some(960)),
        ("0.025", Some(12)),
        ("1/48", Some(10)),
        ("2.00000", Some(960)),
        ("1/480", Some(1)),
        ("600/480", Some(600)),
        ("0.01", None),
        ("0", None),
        ("1/0", None),
        ("1.+5", None),
        ("+1/+2", None),
        ("+2", None),
        ("1.", None),
        (".5", None),
        ("9007199254740993", None),
    ] {
        assert_eq!(whole_steps(s), expected, "{s}");
    }
    let path = store();
    let refused = execute_at(&DispatchCx::new(), &request("k", "0.01"), &path, || {}).unwrap_err();
    let HandlerFault::Refused { code, fields } = refused else {
        panic!("{refused:?}")
    };
    assert_eq!(
        (code.as_str(), fields.pointer.as_str()),
        ("FROB-REF-802", "/seconds")
    );
    assert!(!path.exists());
}

#[test]
fn rollout_match_fail_closed() {
    let pin = lock_pin(&toml::parse(LOCK).unwrap()).unwrap().to_owned();
    let fixture = toml::parse(ORACLE).unwrap();
    let oracle_field = "rollout_2s_digest";
    let digest = fixture
        .get("payload")
        .and_then(toml::Value::as_table)
        .unwrap_or(&fixture)
        .get(oracle_field)
        .and_then(toml::Value::as_str)
        .unwrap();
    assert_eq!(
        compare_oracle(&fixture, &pin, oracle_field, digest),
        ("equal", Some(digest))
    );
    let missing = format!("pin = {pin:?}");
    let stale = format!("pin = \"different-pin\"\n{oracle_field} = {digest:?}");
    for raw in [missing, stale] {
        let fixture = toml::parse(raw.as_bytes()).unwrap();
        let envelope = execute_with_oracle(
            &DispatchCx::new(),
            &request("fixture", "2"),
            &store(),
            &fixture,
            || {},
        )
        .unwrap();
        assert_eq!(envelope.exit().code(), 2);
        assert_eq!(field(result(&envelope), "rollout_match"), "no-fixture");
    }
}

#[test]
fn registry_row_from_verbs_sim() {
    let row = lookup("sim.run").unwrap();
    assert_eq!(
        (row.kind, row.idempotent, row.owner),
        (Kind::Run, false, "frob-dyn")
    );
    assert!(
        row.examples
            .contains(&"frob sim run g1 --tier referee --seconds 2 --key run-m0 --json")
    );
    assert!(crate::handlers::handler_table().contains(row.name));
    use frob_core::refusal::RefusalCode::{
        FrobRef102, FrobRef103, FrobRef111, FrobRef125, FrobRef734, FrobRef790, FrobRef816,
    };
    // 102, 103, 111, 125 and 816 come with robot files.
    assert_eq!(
        row.refusals,
        &[
            FrobRef102, FrobRef103, FrobRef111, FrobRef125, FrobRef734, FrobRef790, FrobRef816
        ]
    );
}

#[test]
fn reexecution_same_run_id_new_trace() {
    let path = store();
    let cx = DispatchCx::new();
    let first = execute_at(&cx, &request("k-a", "2"), &path, || {}).unwrap();
    let second = execute_at(&cx, &request("k-b", "2"), &path, || {}).unwrap();
    let cached = execute_at(&cx, &request("k-a", "2"), &path, || {
        panic!("replay stepped physics")
    })
    .unwrap();
    let (first, second, old) = (result(&first), result(&second), result(&cached));
    for name in ["run", "chunks", "final_state_digest"] {
        assert_eq!(first.get(name), second.get(name), "{name}");
    }
    assert_eq!(old, first);
    assert_ne!(field(first, "trace"), field(second, "trace"));
    assert_eq!(second.get("reproduced").and_then(Tree::as_bool), Some(true));
    let argv = first
        .get("recorded_command")
        .and_then(Tree::as_array)
        .unwrap();
    assert!(argv.iter().all(|arg| arg.as_str() != Some("--key")));
    let ledger = m0::open(&path).unwrap();
    let run = field(first, "run");
    for (table, key) in [
        (TableId::Run, run.to_owned()),
        (TableId::Episode, m0::episode_key(run)),
        (TableId::Execution, field(first, "trace").to_owned()),
        (TableId::Execution, field(second, "trace").to_owned()),
    ] {
        assert!(
            ledger
                .get_committed(table, key.as_bytes())
                .unwrap()
                .is_some()
        );
    }
    assert_eq!(ledger.latest_commit_seq().unwrap().as_u64(), 2);
    let schema = lookup_schema("frob.sim.run.out/1").unwrap();
    Schema::compile(Tree::parse(schema.as_bytes()).unwrap())
        .unwrap()
        .validate(second)
        .unwrap();
    let conflict = execute_at(&cx, &request("k-a", "1/480"), &path, || {
        panic!("conflict stepped physics")
    });
    assert!(matches!(conflict, Err(HandlerFault::Refused {code, ..}) if code == "FROB-REF-803"));
}

#[test]
fn digest_mismatch_is_finding_not_overwrite() {
    let path = store();
    let cx = DispatchCx::new();
    let first = execute_at(&cx, &request("k-a", "1/480"), &path, || {}).unwrap();
    let run = field(result(&first), "run");
    let mut ledger = m0::open(&path).unwrap();
    let key = m0::episode_key(run);
    let original = ledger
        .get_committed(TableId::Episode, key.as_bytes())
        .unwrap()
        .unwrap();
    let original_digest = field(result(&first), "final_state_digest");
    let altered = String::from_utf8(original)
        .unwrap()
        .replace(original_digest, &"0".repeat(64));
    let mut txn = ledger.begin().unwrap();
    txn.put(TableId::Episode, key.as_bytes(), altered.as_bytes())
        .unwrap();
    txn.commit().unwrap();
    let second = execute_at(&cx, &request("k-b", "1/480"), &path, || {}).unwrap();
    assert_eq!(second.exit().code(), 2);
    let findings = result(&second)
        .get("findings")
        .and_then(Tree::as_array)
        .unwrap();
    let mismatch = findings
        .iter()
        .find(|f| field(f, "code") == "digest-mismatch")
        .unwrap();
    assert_eq!(mismatch.get("chunk").and_then(Tree::as_int53), Some(0));
    assert_eq!(field(mismatch, "expected_digest"), "0".repeat(64));
    assert_eq!(field(mismatch, "observed_digest"), original_digest);
    assert_eq!(
        ledger
            .get_committed(TableId::Episode, key.as_bytes())
            .unwrap()
            .unwrap(),
        altered.as_bytes()
    );
    let row = ledger
        .get_committed(TableId::Run, run.as_bytes())
        .unwrap()
        .unwrap();
    assert_eq!(
        field(&Tree::parse(&row).unwrap(), "state"),
        "determinism-violated"
    );
}

#[test]
fn cancel_between_chunks() {
    let path = store();
    let cx = DispatchCx::new();
    let mut chunks = 0;
    let envelope = execute_at(&cx, &request("cancel", "2"), &path, || {
        chunks += 1;
        if chunks == 2 {
            cx.cancel();
        }
    })
    .unwrap();
    assert_eq!(envelope.exit().code(), 2);
    let result = result(&envelope);
    assert_eq!(field(result, "outcome"), "cancelled");
    assert_eq!(result.get("steps").and_then(Tree::as_int53), Some(512));
    let findings = result.get("findings").and_then(Tree::as_array).unwrap();
    let cancellation = findings
        .iter()
        .find(|f| field(f, "code") == "cancelled")
        .unwrap();
    assert_eq!(
        cancellation
            .get("last_completed_chunk")
            .and_then(Tree::as_int53),
        Some(1)
    );
    let key = m0::episode_key(field(result, "run"));
    assert!(
        m0::open(&path)
            .unwrap()
            .get_committed(TableId::Episode, key.as_bytes())
            .unwrap()
            .is_none()
    );
}

#[test]
fn sanity_metrics_recorded() {
    let env = execute_at(
        &DispatchCx::new(),
        &request("metrics", "2"),
        &store(),
        || {},
    )
    .unwrap();
    let t0 = result(&env).get("t0").unwrap();
    let metric = |k| t0.get(k).and_then(Tree::as_f64).unwrap();
    let g = metric("gravity_m_s2");
    assert!((metric("com_drop_m") + 2.0 * g).abs() <= 2.0 * g / 480.0);
    assert!((metric("vertical_momentum_kg_m_s") + 2.0 * g * metric("mass_kg")).abs() < 0.01);
}

fn request_opt(key: Option<&str>, seconds: &str) -> ResolvedRequest {
    let entry = lookup("sim.run").unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [("sim.run".to_owned(), schema)].into(),
        refusals.clone(),
    );
    let req = Request::new(
        "sim.run",
        object([
            ("design", text("g1")),
            ("tier", text("referee")),
            ("seconds", text(seconds)),
        ]),
    )
    .with_common(CommonArgs {
        idempotency_key: key.map(str::to_owned),
        ..Default::default()
    });
    pipeline.prepare(&req).unwrap().unwrap()
}

fn test_stack(receipt_hex: &str, lock_hex: &str, dev: bool) -> StackIdentity {
    use frob_core::stack::{StackLockDigest, StackReceiptHash};
    StackIdentity::new(
        StackReceiptHash::parse(&format!("sr:{receipt_hex}")).unwrap(),
        StackLockDigest::parse(&format!("sl:{lock_hex}")).unwrap(),
        dev,
    )
}

fn assert_refusal_code_and_envelope(
    fault: HandlerFault,
    caller_stack: StackIdentity,
    expected_code: &str,
    expected_exit: u8,
) -> crate::envelope::ReadEnvelope {
    use crate::envelope::{Cost, read_envelope};
    let (code, fields) = match fault {
        HandlerFault::Refused { code, fields } => Some((code, fields)),
        _ => None,
    }
    .expect("expected typed refusal");
    assert_eq!(code, expected_code);
    let env = Envelope::from_code_in(
        embedded_registry().unwrap(),
        "sim.run",
        &code,
        fields,
        Cost::ZERO,
    )
    .unwrap()
    .restamped(caller_stack);
    assert_eq!(env.exit().code(), expected_exit);
    let bytes = env.to_canonical().unwrap();
    let read = read_envelope(bytes.as_bytes()).unwrap();
    assert_eq!(read.stack_receipt(), caller_stack.receipt);
    assert_eq!(read.stack_dev(), caller_stack.dev);
    read
}

#[test]
fn stack_replay_clean_dev_orders_and_unpoisoned_clean_reader() {
    use crate::envelope::read_envelope;
    const HEX_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const LOCK_A: &str = "1111111111111111111111111111111111111111111111111111111111111111";

    let clean = test_stack(HEX_A, LOCK_A, false);
    let dev = test_stack(HEX_A, LOCK_A, true);
    let oracle = toml::parse(ORACLE).unwrap_or_default();
    let cx = DispatchCx::new();

    // Order 1: clean writes first, then dev repeats same key, writes fresh key, and repeats dev->dev.
    let path_c2d = store();
    let req_k1 = request("k-order1-1", "1/480");
    let first_clean =
        execute_with_oracle_and_stack(&cx, &req_k1, &path_c2d, &oracle, clean, || {}).unwrap();
    let first_clean_read = read_envelope(first_clean.to_canonical().unwrap().as_bytes()).unwrap();
    assert!(!first_clean_read.stack_dev());
    let run_clean = field(result(&first_clean), "run").to_owned();
    let trace_clean_1 = field(result(&first_clean), "trace").to_owned();

    let meta_k1 = m0::request_key(&req_k1.principal, "k-order1-1").unwrap();
    let snap_meta_before = m0::open(&path_c2d)
        .unwrap()
        .get_committed(TableId::Meta, meta_k1.as_bytes())
        .unwrap()
        .unwrap();
    let snap_ep_before = m0::open(&path_c2d)
        .unwrap()
        .get_committed(TableId::Episode, m0::episode_key(&run_clean).as_bytes())
        .unwrap()
        .unwrap();
    let snap_seq_before = m0::open(&path_c2d)
        .unwrap()
        .latest_commit_seq()
        .unwrap()
        .as_u64();

    // Clean -> Dev on repeated key refuses with FROB-REF-890 exit 3 and leaves store untouched.
    let err_c2d = execute_with_oracle_and_stack(&cx, &req_k1, &path_c2d, &oracle, dev, || {
        panic!("clean->dev repeated key must refuse before stepping physics")
    })
    .unwrap_err();
    let env_c2d = assert_refusal_code_and_envelope(err_c2d, dev, "FROB-REF-890", 3);
    let repairs: Vec<&str> = env_c2d
        .tree()
        .get("refusal")
        .and_then(|r| r.get("repairs"))
        .and_then(Tree::as_array)
        .unwrap()
        .iter()
        .filter_map(|r| r.get("action").and_then(Tree::as_str))
        .collect();
    assert_eq!(
        repairs,
        vec!["result.revalidate", "rerun", "present-separately"]
    );
    assert_eq!(
        m0::open(&path_c2d)
            .unwrap()
            .latest_commit_seq()
            .unwrap()
            .as_u64(),
        snap_seq_before
    );
    assert_eq!(
        m0::open(&path_c2d)
            .unwrap()
            .get_committed(TableId::Meta, meta_k1.as_bytes())
            .unwrap()
            .unwrap(),
        snap_meta_before
    );

    // Dev fresh key runs under its own distinct RunId (reproduced=false, stack_dev=true).
    let req_dev_fresh = request("k-order1-dev", "1/480");
    let dev_first =
        execute_with_oracle_and_stack(&cx, &req_dev_fresh, &path_c2d, &oracle, dev, || {}).unwrap();
    let dev_first_read = read_envelope(dev_first.to_canonical().unwrap().as_bytes()).unwrap();
    assert!(dev_first_read.stack_dev());
    let run_dev = field(result(&dev_first), "run").to_owned();
    assert_ne!(run_dev, run_clean);
    assert_eq!(
        result(&dev_first).get("reproduced").and_then(Tree::as_bool),
        Some(false)
    );

    // Dev -> Dev repeated key refuses with FROB-REF-890 exit 3.
    let err_d2d_key =
        execute_with_oracle_and_stack(&cx, &req_dev_fresh, &path_c2d, &oracle, dev, || {
            panic!("dev->dev repeated key must refuse before stepping physics")
        })
        .unwrap_err();
    assert_refusal_code_and_envelope(err_d2d_key, dev, "FROB-REF-890", 3);

    // Dev -> Dev fresh key hits stored dev episode -> refuses with FROB-REF-890 exit 3, no false reproduced.
    let seq_before_d2d_ep = m0::open(&path_c2d)
        .unwrap()
        .latest_commit_seq()
        .unwrap()
        .as_u64();
    let err_d2d_ep = execute_with_oracle_and_stack(
        &cx,
        &request("k-order1-dev-2", "1/480"),
        &path_c2d,
        &oracle,
        dev,
        || {},
    )
    .unwrap_err();
    assert_refusal_code_and_envelope(err_d2d_ep, dev, "FROB-REF-890", 3);
    assert_eq!(
        m0::open(&path_c2d)
            .unwrap()
            .latest_commit_seq()
            .unwrap()
            .as_u64(),
        seq_before_d2d_ep
    );

    // Clean re-opens the store: original receipt and episode are unpoisoned.
    let clean_replay =
        execute_with_oracle_and_stack(&cx, &req_k1, &path_c2d, &oracle, clean, || {
            panic!("clean replay must not step physics")
        })
        .unwrap();
    let clean_replay_read = read_envelope(clean_replay.to_canonical().unwrap().as_bytes()).unwrap();
    assert!(!clean_replay_read.stack_dev());
    assert_eq!(
        clean_replay_read
            .tree()
            .get("idempotent_replay")
            .and_then(Tree::as_bool),
        Some(true)
    );
    assert_eq!(field(result(&clean_replay), "trace"), trace_clean_1);
    assert_eq!(
        m0::open(&path_c2d)
            .unwrap()
            .get_committed(TableId::Episode, m0::episode_key(&run_clean).as_bytes())
            .unwrap()
            .unwrap(),
        snap_ep_before
    );

    let clean_reexec = execute_with_oracle_and_stack(
        &cx,
        &request("k-order1-clean-2", "1/480"),
        &path_c2d,
        &oracle,
        clean,
        || {},
    )
    .unwrap();
    assert_eq!(field(result(&clean_reexec), "run"), run_clean);
    assert_ne!(field(result(&clean_reexec), "trace"), trace_clean_1);
    assert_eq!(
        result(&clean_reexec)
            .get("reproduced")
            .and_then(Tree::as_bool),
        Some(true)
    );

    // Order 2: dev writes first, clean repeats same key (890), then clean fresh key runs cleanly.
    let path_d2c = store();
    let req_o2 = request("k-order2-1", "1/480");
    let dev_o2 =
        execute_with_oracle_and_stack(&cx, &req_o2, &path_d2c, &oracle, dev, || {}).unwrap();
    let run_dev_o2 = field(result(&dev_o2), "run").to_owned();
    let seq_o2 = m0::open(&path_d2c)
        .unwrap()
        .latest_commit_seq()
        .unwrap()
        .as_u64();

    let err_d2c = execute_with_oracle_and_stack(&cx, &req_o2, &path_d2c, &oracle, clean, || {
        panic!("dev->clean repeated key must refuse before stepping physics")
    })
    .unwrap_err();
    assert_refusal_code_and_envelope(err_d2c, clean, "FROB-REF-890", 3);
    assert_eq!(
        m0::open(&path_d2c)
            .unwrap()
            .latest_commit_seq()
            .unwrap()
            .as_u64(),
        seq_o2
    );

    let clean_o2 = execute_with_oracle_and_stack(
        &cx,
        &request("k-order2-clean-1", "1/480"),
        &path_d2c,
        &oracle,
        clean,
        || {},
    )
    .unwrap();
    assert_ne!(field(result(&clean_o2), "run"), run_dev_o2);
    assert_eq!(
        result(&clean_o2).get("reproduced").and_then(Tree::as_bool),
        Some(false)
    );
    let clean_o2_rep = execute_with_oracle_and_stack(
        &cx,
        &request("k-order2-clean-2", "1/480"),
        &path_d2c,
        &oracle,
        clean,
        || {},
    )
    .unwrap();
    assert_eq!(
        result(&clean_o2_rep)
            .get("reproduced")
            .and_then(Tree::as_bool),
        Some(true)
    );
}

#[test]
fn stack_changed_receipt_legacy_catalog_nokey_cancel_and_race() {
    use crate::envelope::read_envelope;
    const HEX_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HEX_B: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab";
    const LOCK_A: &str = "1111111111111111111111111111111111111111111111111111111111111111";

    let clean_a = test_stack(HEX_A, LOCK_A, false);
    let clean_b = test_stack(HEX_B, LOCK_A, false);
    let dev_a = test_stack(HEX_A, LOCK_A, true);
    let oracle = toml::parse(ORACLE).unwrap_or_default();
    let cx = DispatchCx::new();

    // 1. Changed receipt with equal lock -> FROB-REF-890.
    let path = store();
    let req_k = request("k-receipt", "1/480");
    let env_a = execute_with_oracle_and_stack(&cx, &req_k, &path, &oracle, clean_a, || {}).unwrap();
    let run_a = field(result(&env_a), "run").to_owned();
    let err_b = execute_with_oracle_and_stack(&cx, &req_k, &path, &oracle, clean_b, || {
        panic!("changed receipt must refuse before stepping")
    })
    .unwrap_err();
    let env_b = assert_refusal_code_and_envelope(err_b, clean_b, "FROB-REF-890", 3);
    assert_eq!(
        env_b
            .tree()
            .get("refusal")
            .and_then(|r| r.get("observed"))
            .and_then(Tree::as_str),
        Some(format!("sr:{HEX_A}").as_str())
    );
    assert_eq!(
        env_b
            .tree()
            .get("refusal")
            .and_then(|r| r.get("required"))
            .and_then(Tree::as_str),
        Some(format!("sr:{HEX_B}").as_str())
    );

    // 2. Incomplete legacy rows (Meta & Episode without `stack`) refuse with FROB-REF-890.
    let legacy_path = store();
    let req_leg = request("k-legacy", "1/480");
    let seed_env =
        execute_with_oracle_and_stack(&cx, &req_leg, &legacy_path, &oracle, clean_a, || {})
            .unwrap();
    let leg_run = field(result(&seed_env), "run").to_owned();
    let leg_meta_key = m0::request_key(&req_leg.principal, "k-legacy").unwrap();
    let leg_ep_key = m0::episode_key(&leg_run);
    {
        let mut ledger = m0::open(&legacy_path).unwrap();
        let meta_tree = Tree::parse(
            &ledger
                .get_committed(TableId::Meta, leg_meta_key.as_bytes())
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        let legacy_meta = object([
            (
                "request_digest",
                meta_tree.get("request_digest").unwrap().clone(),
            ),
            ("result", meta_tree.get("result").unwrap().clone()),
        ])
        .to_canonical()
        .unwrap();
        let ep_tree = Tree::parse(
            &ledger
                .get_committed(TableId::Episode, leg_ep_key.as_bytes())
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        let legacy_ep = object([
            ("run_id", ep_tree.get("run_id").unwrap().clone()),
            ("chunks", ep_tree.get("chunks").unwrap().clone()),
        ])
        .to_canonical()
        .unwrap();
        let mut txn = ledger.begin().unwrap();
        txn.put(
            TableId::Meta,
            leg_meta_key.as_bytes(),
            legacy_meta.as_bytes(),
        )
        .unwrap();
        txn.put(
            TableId::Episode,
            leg_ep_key.as_bytes(),
            legacy_ep.as_bytes(),
        )
        .unwrap();
        txn.commit().unwrap();
    }
    let err_leg_meta =
        execute_with_oracle_and_stack(&cx, &req_leg, &legacy_path, &oracle, clean_a, || {})
            .unwrap_err();
    assert_refusal_code_and_envelope(err_leg_meta, clean_a, "FROB-REF-890", 3);
    let err_leg_ep = execute_with_oracle_and_stack(
        &cx,
        &request("k-legacy-fresh", "1/480"),
        &legacy_path,
        &oracle,
        clean_a,
        || {},
    )
    .unwrap_err();
    assert_refusal_code_and_envelope(err_leg_ep, clean_a, "FROB-REF-890", 3);

    // 3. Different catalog under same key and same clean stack -> FROB-REF-803.
    let cat_path = store();
    let req_cat = request("k-cat", "1/480");
    let _ =
        execute_with_oracle_and_stack(&cx, &req_cat, &cat_path, &oracle, clean_a, || {}).unwrap();
    let cat_meta_key = m0::request_key(&req_cat.principal, "k-cat").unwrap();
    {
        let mut ledger = m0::open(&cat_path).unwrap();
        let raw = ledger
            .get_committed(TableId::Meta, cat_meta_key.as_bytes())
            .unwrap()
            .unwrap();
        let mut tree = Tree::parse(&raw).unwrap();
        if let Tree::Obj(ref mut members) = tree {
            if let Some((_, value)) = members.iter_mut().find(|(k, _)| k == "model_id") {
                *value = text("m:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff");
            } else {
                members.push((
                    "model_id".to_owned(),
                    text("m:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"),
                ));
            }
        }
        let rewritten = tree.to_canonical().unwrap();
        let mut txn = ledger.begin().unwrap();
        txn.put(TableId::Meta, cat_meta_key.as_bytes(), rewritten.as_bytes())
            .unwrap();
        txn.commit().unwrap();
    }
    let err_cat = execute_with_oracle_and_stack(&cx, &req_cat, &cat_path, &oracle, clean_a, || {})
        .unwrap_err();
    assert_refusal_code_and_envelope(err_cat, clean_a, "FROB-REF-803", 7);

    // 4. No-key behavior: clean reproduces, dev refuses on second run.
    let nokey_path = store();
    let req_nk = request_opt(None, "1/480");
    let nk1 =
        execute_with_oracle_and_stack(&cx, &req_nk, &nokey_path, &oracle, clean_a, || {}).unwrap();
    assert_eq!(
        result(&nk1).get("reproduced").and_then(Tree::as_bool),
        Some(false)
    );
    let nk2 =
        execute_with_oracle_and_stack(&cx, &req_nk, &nokey_path, &oracle, clean_a, || {}).unwrap();
    assert_eq!(
        result(&nk2).get("reproduced").and_then(Tree::as_bool),
        Some(true)
    );
    let nk_dev1 =
        execute_with_oracle_and_stack(&cx, &req_nk, &nokey_path, &oracle, dev_a, || {}).unwrap();
    assert!(
        read_envelope(nk_dev1.to_canonical().unwrap().as_bytes())
            .unwrap()
            .stack_dev()
    );
    let err_nk_dev2 =
        execute_with_oracle_and_stack(&cx, &req_nk, &nokey_path, &oracle, dev_a, || {})
            .unwrap_err();
    assert_refusal_code_and_envelope(err_nk_dev2, dev_a, "FROB-REF-890", 3);

    // 5. Cancelled writer binds stack, blocks cross-stack replay, replays cleanly on same stack.
    let cancel_path = store();
    let cancel_cx = DispatchCx::new();
    let req_cancel = request("k-cancel-stack", "2");
    let mut seen_chunks = 0;
    let cancelled_env = execute_with_oracle_and_stack(
        &cancel_cx,
        &req_cancel,
        &cancel_path,
        &oracle,
        clean_a,
        || {
            seen_chunks += 1;
            if seen_chunks == 1 {
                cancel_cx.cancel();
            }
        },
    )
    .unwrap();
    assert_eq!(cancelled_env.exit().code(), 2);
    let err_cancel_dev = execute_with_oracle_and_stack(
        &DispatchCx::new(),
        &req_cancel,
        &cancel_path,
        &oracle,
        dev_a,
        || panic!("cross-stack cancelled replay must refuse before stepping"),
    )
    .unwrap_err();
    assert_refusal_code_and_envelope(err_cancel_dev, dev_a, "FROB-REF-890", 3);
    let replay_cancel = execute_with_oracle_and_stack(
        &DispatchCx::new(),
        &req_cancel,
        &cancel_path,
        &oracle,
        clean_a,
        || panic!("same-stack cancelled replay must not step"),
    )
    .unwrap();
    assert_eq!(replay_cancel.exit().code(), 2);
    assert_eq!(field(result(&replay_cancel), "outcome"), "cancelled");

    // 6. Transaction race: competing DEV writer commits same key between fast path and txn.
    let race_path = store();
    let req_race = request("k-race", "1/480");
    let race_path_clone = race_path.clone();
    let oracle_clone = oracle.clone();
    let mut raced = false;
    let err_race =
        execute_with_oracle_and_stack(&cx, &req_race, &race_path, &oracle, clean_a, || {
            if !raced {
                raced = true;
                let _ = execute_with_oracle_and_stack(
                    &DispatchCx::new(),
                    &request("k-race", "1/480"),
                    &race_path_clone,
                    &oracle_clone,
                    dev_a,
                    || {},
                )
                .expect("competing dev writer commits first");
            }
        })
        .unwrap_err();
    assert_refusal_code_and_envelope(err_race, clean_a, "FROB-REF-890", 3);
    assert_eq!(
        m0::open(&race_path)
            .unwrap()
            .latest_commit_seq()
            .unwrap()
            .as_u64(),
        1,
        "refused clean loser must not commit over competing dev winner"
    );
    assert!(
        m0::open(&race_path)
            .unwrap()
            .get_committed(TableId::Run, run_a.as_bytes())
            .unwrap()
            .is_none(),
        "clean loser must not leave a partial Run row after in-transaction refusal"
    );
}

#[test]
fn perturb_one_ulp_avoids_subnormal_at_zero() {
    let at_zero = perturb_one_ulp(0.0);
    assert!(at_zero.is_normal());
    assert_eq!(at_zero.to_bits(), f64::EPSILON.to_bits());
    assert_ne!(at_zero.to_bits(), 0.0_f64.next_up().to_bits());

    assert_eq!(perturb_one_ulp(1.0).to_bits(), 1.0_f64.next_up().to_bits());
    assert_eq!(perturb_one_ulp(2.0).to_bits(), 2.0_f64.next_up().to_bits());
    assert!(perturb_one_ulp(-0.5) > -0.5);
    assert!(perturb_one_ulp(-2.0) > -2.0);
}

#[cfg(feature = "conformance")]
fn request_perturbed(key: &str, seconds: &str) -> ResolvedRequest {
    let entry = lookup("sim.run").unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [("sim.run".to_owned(), schema)].into(),
        refusals.clone(),
    );
    let req = Request::new(
        "sim.run",
        object([
            ("design", text("g1")),
            ("tier", text("referee")),
            ("seconds", text(seconds)),
            ("perturb_ulp", text("q0")),
        ]),
    )
    .with_common(CommonArgs {
        idempotency_key: Some(key.into()),
        ..Default::default()
    });
    pipeline.prepare(&req).unwrap().unwrap()
}

#[cfg(feature = "conformance")]
#[test]
fn perturb_ulp_changes_fd_and_rollout_digests() {
    let path = store();
    let cx = DispatchCx::new();
    let pin = foundation_pin().unwrap();

    let base_env = execute_at(&cx, &request("k-base", "2"), &path, || {}).unwrap();
    let base_res = result(&base_env);
    let base_run = field(base_res, "run").to_owned();
    let base_final = field(base_res, "final_state_digest").to_owned();
    let base_fd = field(base_res.get("t0").unwrap(), "forward_dynamics_digest").to_owned();
    let base_chunks: Vec<String> = base_res
        .get("chunks")
        .and_then(Tree::as_array)
        .unwrap()
        .iter()
        .map(|chunk| field(chunk, "state_digest").to_owned())
        .collect();
    assert_eq!(base_chunks.len(), 4);

    // Build an oracle fixture pinned to the unperturbed run so this test verifies
    // perturbation survival across all 960 steps on both Linux x86_64 and macOS arm64.
    let self_oracle_toml = format!(
        "pin = {pin:?}\n[payload]\nfd_digest = {base_fd:?}\nrollout_2s_digest = {base_final:?}\n"
    );
    let self_oracle = toml::parse(self_oracle_toml.as_bytes()).unwrap();

    let perturbed_env = execute_with_oracle(
        &cx,
        &request_perturbed("k-perturb", "2"),
        &path,
        &self_oracle,
        || {},
    )
    .unwrap();
    assert_eq!(perturbed_env.exit().code(), 2);
    let perturbed_res = result(&perturbed_env);
    let perturbed_run = field(perturbed_res, "run");
    let perturbed_final = field(perturbed_res, "final_state_digest");
    let perturbed_fd = field(perturbed_res.get("t0").unwrap(), "forward_dynamics_digest");
    assert_ne!(perturbed_run, base_run);
    assert_ne!(perturbed_fd, base_fd);
    assert_ne!(perturbed_final, base_final);
    assert_eq!(field(perturbed_res, "oracle_match"), "different");
    assert_eq!(field(perturbed_res, "rollout_match"), "different");

    let perturbed_chunks: Vec<&str> = perturbed_res
        .get("chunks")
        .and_then(Tree::as_array)
        .unwrap()
        .iter()
        .map(|chunk| field(chunk, "state_digest"))
        .collect();
    assert_eq!(perturbed_chunks.len(), base_chunks.len());
    for (idx, (base_digest, perturbed_digest)) in
        base_chunks.iter().zip(&perturbed_chunks).enumerate()
    {
        assert_ne!(
            base_digest.as_str(),
            *perturbed_digest,
            "chunk {idx} state digest must differ under --perturb-ulp q0"
        );
    }

    let ledger = m0::open(&path).unwrap();
    assert!(
        ledger
            .get_committed(TableId::Run, perturbed_run.as_bytes())
            .unwrap()
            .is_some()
    );
    assert!(
        ledger
            .get_committed(TableId::Episode, m0::episode_key(perturbed_run).as_bytes())
            .unwrap()
            .is_some()
    );
}

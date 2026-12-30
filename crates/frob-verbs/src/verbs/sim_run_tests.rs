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
    let auto = ("controller", "auto");
    assert_eq!(applies(&[("design", "g1"), auto, profile]), Ok(()));
    assert_eq!(applies(&[("design", "robot.fbot"), auto, profile]), Ok(()));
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
        FrobRef102, FrobRef103, FrobRef111, FrobRef125, FrobRef421, FrobRef734, FrobRef790,
        FrobRef816, FrobRef902,
    };
    // 102, 103, 111, 125 and 816 come with robot files, 421 with `--controller auto`, 902 with `--mission`.
    assert_eq!(
        row.refusals,
        &[
            FrobRef102, FrobRef103, FrobRef111, FrobRef125, FrobRef421, FrobRef734, FrobRef790,
            FrobRef816, FrobRef902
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

fn live_pipeline_for(verb: &str) -> Pipeline {
    let entry = lookup(verb).unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &merged, refusals).unwrap();
    Pipeline::new(
        vec![*entry],
        [(verb.to_owned(), schema)].into(),
        refusals.clone(),
    )
}

fn live_runner_for(verb: &str, path: &std::path::Path) -> crate::dispatch::InProcess {
    crate::dispatch::InProcess::new(live_pipeline_for(verb), crate::handlers::handler_table())
        .with_store_path(path)
}

fn live_runner(path: &std::path::Path) -> crate::dispatch::InProcess {
    live_runner_for("sim.run", path)
}

fn live_request(verb: &str, body: &str, key: &str) -> Request {
    let mut req =
        Request::new(verb, Tree::parse(body.as_bytes()).unwrap()).with_common(CommonArgs {
            idempotency_key: Some(key.to_owned()),
            ..Default::default()
        });
    req.envelope_token = None;
    req
}

fn live_sim_request(body: &str, key: &str) -> Request {
    live_request("sim.run", body, key)
}

fn sim_meta_key(key: &str) -> String {
    m0::request_key("local", key).unwrap()
}

fn eval_meta_key(key: &str) -> String {
    let raw = Tree::Arr(vec![text("local"), text("eval.run"), text(key)])
        .to_canonical()
        .unwrap();
    format!("eval.run/key/{}", hash_blob(raw.as_bytes()))
}

fn submit_live(
    runner: &crate::dispatch::InProcess,
    cx: &DispatchCx,
    req: &Request,
) -> crate::dispatch::WireEnvelope {
    use crate::dispatch::Dispatch as _;
    let (_, env) = runner
        .submit(cx, req)
        .expect("live dispatch submit ok")
        .into_parts()
        .expect("live terminal envelope");
    env
}

fn meter_pending_count(path: &std::path::Path) -> usize {
    let ledger = m0::open(path).unwrap();
    let raw = ledger
        .get_committed(TableId::Meta, b"envelope_meter/1/index")
        .unwrap()
        .expect("meter index must exist on reopened ledger");
    let index = Tree::parse(&raw).unwrap();
    index
        .get("pending")
        .and_then(Tree::as_array)
        .expect("pending array in meter index")
        .len()
}

fn meter_worlds_stepped(path: &std::path::Path) -> i64 {
    crate::envelope_meter::Meter::at(path)
        .snapshot()
        .unwrap()
        .get("worlds_stepped")
        .and_then(Tree::as_int53)
        .unwrap()
}

fn meter_adhoc_rows(path: &std::path::Path) -> u64 {
    crate::envelope_meter::Meter::at(path)
        .total("adhoc")
        .unwrap()
        .rows
}

fn assert_meter_outcome_on_reopen(
    path: &std::path::Path,
    env: &crate::dispatch::WireEnvelope,
    expected_outcome: &str,
) {
    let meter_row = env
        .tree()
        .get("delta")
        .and_then(|d| d.get("envelope_meter"))
        .expect("envelope carries delta.envelope_meter");
    assert_eq!(
        meter_row.get("outcome").and_then(Tree::as_str),
        Some(expected_outcome),
        "envelope_meter outcome mismatch: {}",
        env.as_str()
    );
    let token = meter_row
        .get("token")
        .and_then(Tree::as_str)
        .expect("envelope_meter row carries token");
    let reopened = crate::envelope_meter::Meter::at(path)
        .row(token)
        .unwrap()
        .expect("settled meter row must persist on reopen");
    assert_eq!(reopened, *meter_row, "reopened meter row must match delta");
    assert_eq!(meter_pending_count(path), 0, "no pending permits may leak");
}

fn assert_no_cancelled_finding(env: &crate::dispatch::WireEnvelope) {
    let findings = env
        .tree()
        .get("result")
        .and_then(|r| r.get("findings"))
        .and_then(Tree::as_array);
    if let Some(items) = findings {
        assert!(
            !items
                .iter()
                .any(|f| f.get("code").and_then(Tree::as_str) == Some("cancelled")),
            "completed run must not carry a cancelled finding: {}",
            env.as_str()
        );
    }
}

fn assert_budget_refusal_702(path: &std::path::Path, env: &crate::dispatch::WireEnvelope) {
    assert_eq!(env.exit().code(), 4, "{}", env.as_str());
    assert_eq!(env.refusal_code(), Some("FROB-REF-702"), "{}", env.as_str());
    assert_eq!(env.tree().get("ok"), Some(&Tree::Bool(false)));
    assert!(
        env.tree().get("result").is_none(),
        "budget stop must not publish a partial result: {}",
        env.as_str()
    );
    assert!(
        env.tree().get("idempotent_replay").is_none(),
        "budget stop must not claim idempotent replay: {}",
        env.as_str()
    );
    let refusal = env.tree().get("refusal").expect("refusal block");
    assert_eq!(
        refusal.get("pointer").and_then(Tree::as_str),
        Some("/budget/wall_seconds")
    );
    assert_eq!(
        refusal.get("retry").and_then(Tree::as_str),
        Some("after-change")
    );
    assert_meter_outcome_on_reopen(path, env, "timed-out");
}

fn assert_rows_absent_on_reopen(
    path: &std::path::Path,
    meta_keys: &[String],
    run_ids: &[&str],
    episode_keys: &[String],
) {
    let ledger = m0::open(path).unwrap();
    for key in meta_keys {
        assert!(
            ledger
                .get_committed(TableId::Meta, key.as_bytes())
                .unwrap()
                .is_none(),
            "stopped key `{key}` must not leave a Meta replay receipt"
        );
    }
    for run_id in run_ids {
        assert!(
            ledger
                .get_committed(TableId::Run, run_id.as_bytes())
                .unwrap()
                .is_none(),
            "stopped run `{run_id}` must not write TableId::Run"
        );
    }
    for ep_key in episode_keys {
        assert!(
            ledger
                .get_committed(TableId::Episode, ep_key.as_bytes())
                .unwrap()
                .is_none(),
            "stopped run must not write TableId::Episode `{ep_key}`"
        );
    }
}

fn assert_replay_without_charging(
    path: &std::path::Path,
    verb: &str,
    req: &Request,
    original: &crate::dispatch::WireEnvelope,
    expected_steps: i64,
    expected_rows: u64,
) {
    let device_us_before = crate::envelope_meter::Meter::at(path)
        .total("adhoc")
        .unwrap()
        .device_us;
    let replay = submit_live(&live_runner_for(verb, path), &DispatchCx::new(), req);
    assert_eq!(replay.exit(), original.exit(), "{}", replay.as_str());
    assert_eq!(
        replay.tree().get("idempotent_replay"),
        Some(&Tree::Bool(true)),
        "{}",
        replay.as_str()
    );
    assert!(
        replay.tree().get("delta").is_none(),
        "preflight replay must not admit or settle a meter row: {}",
        replay.as_str()
    );
    assert_eq!(replay.tree().get("result"), original.tree().get("result"));
    assert_eq!(meter_worlds_stepped(path), expected_steps);
    let total_after = crate::envelope_meter::Meter::at(path)
        .total("adhoc")
        .unwrap();
    assert_eq!(total_after.rows, expected_rows);
    assert_eq!(total_after.device_us, device_us_before);
    assert_eq!(meter_pending_count(path), 0);
}

fn tamper_committed_row(path: &std::path::Path, table: TableId, key: &str, from: &str, to: &str) {
    let mut ledger = m0::open(path).unwrap();
    let raw = ledger
        .get_committed(table, key.as_bytes())
        .unwrap()
        .expect("target row must exist before tampering");
    let text_row = std::str::from_utf8(&raw).unwrap();
    let changed = text_row.replace(from, to);
    assert_ne!(changed, text_row, "tamper pattern `{from}` must match row");
    let mut txn = ledger.begin().unwrap();
    txn.put(table, key.as_bytes(), changed.as_bytes()).unwrap();
    txn.commit().unwrap();
}

#[test]
fn solo_budget_expiry_before_publication_late_finalizer_and_failure_preservation() {
    use crate::dispatch::in_process::TestWallBoundary;

    let body_257 = r#"{"design":"g1","tier":"referee","seconds":"257/480","seed":"0"}"#;
    let body_2s = r#"{"design":"g1","tier":"referee","seconds":"2","seed":"0"}"#;
    let body_short = r#"{"design":"g1","tier":"referee","seconds":"1/480","seed":"0"}"#;

    // 1. Late finalizer after commit must never replace a committed solo result with 702
    //    (covers both 2-chunk 257-step and full 2s 960-step G1 rollouts), and yields the
    //    real run_id for verifying TableId::Run / TableId::Episode absence below.
    let mut run_257 = String::new();
    for (key, body, expected_steps) in [
        ("late-257", body_257, 257_i64),
        ("late-2s", body_2s, 960_i64),
    ] {
        let late_path = store();
        let req = live_sim_request(body, key);
        let env = submit_live(
            &live_runner(&late_path).with_test_wall_boundary(TestWallBoundary::ExpireBeforeFinish),
            &DispatchCx::new(),
            &req,
        );
        assert_eq!(env.tree().get("ok"), Some(&Tree::Bool(true)), "{key}");
        assert_no_cancelled_finding(&env);
        let res = env.tree().get("result").expect("committed result present");
        assert_eq!(field(res, "outcome"), "completed", "{key}");
        assert_eq!(
            res.get("steps").and_then(Tree::as_int53),
            Some(expected_steps)
        );
        assert_meter_outcome_on_reopen(&late_path, &env, "completed");
        assert_eq!(meter_worlds_stepped(&late_path), expected_steps, "{key}");
        assert_eq!(meter_adhoc_rows(&late_path), 1, "{key}");
        assert_replay_without_charging(&late_path, "sim.run", &req, &env, expected_steps, 1);
        if key == "late-257" {
            run_257 = field(res, "run").to_owned();
        }
    }
    let ep_257 = m0::episode_key(&run_257);

    let path = store();
    let cx = DispatchCx::new();

    // 2. Prior committed telemetry on the same ledger survives later budget stops untouched.
    let prior_req = live_sim_request(body_short, "solo-prior");
    let prior = submit_live(&live_runner(&path), &cx, &prior_req);
    assert_eq!(prior.tree().get("ok"), Some(&Tree::Bool(true)));
    assert_no_cancelled_finding(&prior);
    let prior_res = prior.tree().get("result").unwrap();
    let prior_run = field(prior_res, "run").to_owned();
    let prior_trace = field(prior_res, "trace").to_owned();
    assert_meter_outcome_on_reopen(&path, &prior, "completed");
    assert_eq!(meter_worlds_stepped(&path), 1);

    // 3. Immediate expiry (0 steps), mid-run expiry after chunk 0 (256 steps), and
    //    post-staging rollback immediately before txn.commit() (257 steps accounted once).
    for (key, boundary, expected_total_steps, expected_rows) in [
        ("solo-zero", TestWallBoundary::ImmediateExpiry, 1_i64, 2_u64),
        (
            "solo-mid",
            TestWallBoundary::ExpireAfterCancelPolls(1),
            1 + 256,
            3,
        ),
        (
            "solo-precommit",
            TestWallBoundary::ExpireAfterStagingBeforeCommit,
            1 + 256 + 257,
            4,
        ),
    ] {
        let stopped = submit_live(
            &live_runner(&path).with_test_wall_boundary(boundary),
            &cx,
            &live_sim_request(body_257, key),
        );
        assert_budget_refusal_702(&path, &stopped);
        assert_eq!(meter_worlds_stepped(&path), expected_total_steps, "{key}");
        assert_eq!(meter_adhoc_rows(&path), expected_rows, "{key}");
    }

    let stopped_meta: Vec<String> = ["solo-zero", "solo-mid", "solo-precommit"]
        .into_iter()
        .map(sim_meta_key)
        .collect();
    assert_rows_absent_on_reopen(&path, &stopped_meta, &[&run_257], &[ep_257]);
    {
        let ledger = m0::open(&path).unwrap();
        for (table, key) in [
            (TableId::Run, prior_run.as_str()),
            (TableId::Episode, m0::episode_key(&prior_run).as_str()),
            (TableId::Execution, prior_trace.as_str()),
        ] {
            assert!(
                ledger
                    .get_committed(table, key.as_bytes())
                    .unwrap()
                    .is_some(),
                "prior committed telemetry must be preserved"
            );
        }
    }

    // 4. Same-key retry under an expired wall limit cannot reveal any hidden replay.
    let mid_retry_stopped = submit_live(
        &live_runner(&path).with_test_wall_boundary(TestWallBoundary::ImmediateExpiry),
        &cx,
        &live_sim_request(body_257, "solo-mid"),
    );
    assert_budget_refusal_702(&path, &mid_retry_stopped);
    assert_eq!(meter_worlds_stepped(&path), 1 + 256 + 257);
    assert_eq!(meter_adhoc_rows(&path), 5);

    // 5. Changed request under a new key completes cleanly.
    let changed_new_key = submit_live(
        &live_runner(&path),
        &cx,
        &live_sim_request(body_short, "solo-new-key"),
    );
    assert_eq!(changed_new_key.tree().get("ok"), Some(&Tree::Bool(true)));
    assert_no_cancelled_finding(&changed_new_key);
    assert_meter_outcome_on_reopen(&path, &changed_new_key, "completed");
    assert_eq!(meter_worlds_stepped(&path), 1 + 256 + 257 + 1);

    // 6. Retrying the previously budget-stopped key with normal budget executes fresh,
    //    then replays without charging, and preserves FROB-REF-803 conflict checks.
    let mid_req = live_sim_request(body_257, "solo-mid");
    let fresh_done = submit_live(&live_runner(&path), &cx, &mid_req);
    assert_eq!(fresh_done.tree().get("ok"), Some(&Tree::Bool(true)));
    assert!(fresh_done.tree().get("idempotent_replay").is_none());
    assert_no_cancelled_finding(&fresh_done);
    let done_res = fresh_done.tree().get("result").unwrap();
    assert_eq!(field(done_res, "outcome"), "completed");
    assert_eq!(done_res.get("steps").and_then(Tree::as_int53), Some(257));
    assert_meter_outcome_on_reopen(&path, &fresh_done, "completed");
    let stepped_after_fresh = 1 + 256 + 257 + 1 + 257;
    assert_eq!(meter_worlds_stepped(&path), stepped_after_fresh);
    assert_eq!(meter_adhoc_rows(&path), 7);

    assert_replay_without_charging(
        &path,
        "sim.run",
        &mid_req,
        &fresh_done,
        stepped_after_fresh,
        7,
    );
    assert_replay_without_charging(&path, "sim.run", &prior_req, &prior, stepped_after_fresh, 7);

    let conflict_req = live_sim_request(body_short, "solo-mid");
    let conflict = submit_live(&live_runner(&path), &cx, &conflict_req);
    assert_eq!(conflict.exit().code(), 7, "{}", conflict.as_str());
    assert_eq!(conflict.refusal_code(), Some("FROB-REF-803"));
    assert_eq!(meter_worlds_stepped(&path), stepped_after_fresh);
    assert_eq!(meter_adhoc_rows(&path), 7);

    // 7. When a metered run hits replay or a failure while admission is already expired
    //    (reserve_before_check + ImmediateExpiry), neither valid replay nor FROB-REF-803
    //    nor a corrupt-receipt FROB-REF-990 may be masked as FROB-REF-702.
    let raced_replay = submit_live(
        &live_runner(&path)
            .with_reserve_before_check(true)
            .with_test_wall_boundary(TestWallBoundary::ImmediateExpiry),
        &cx,
        &mid_req,
    );
    assert_eq!(raced_replay.exit(), fresh_done.exit());
    assert_eq!(
        raced_replay.tree().get("idempotent_replay"),
        Some(&Tree::Bool(true))
    );
    assert_meter_outcome_on_reopen(&path, &raced_replay, "completed");
    assert_eq!(meter_worlds_stepped(&path), stepped_after_fresh);
    assert_eq!(meter_adhoc_rows(&path), 8);

    let expired_conflict = submit_live(
        &live_runner(&path)
            .with_reserve_before_check(true)
            .with_test_wall_boundary(TestWallBoundary::ImmediateExpiry),
        &cx,
        &conflict_req,
    );
    assert_eq!(
        expired_conflict.exit().code(),
        7,
        "{}",
        expired_conflict.as_str()
    );
    assert_eq!(expired_conflict.refusal_code(), Some("FROB-REF-803"));
    assert_meter_outcome_on_reopen(&path, &expired_conflict, "failed");
    assert_eq!(meter_adhoc_rows(&path), 9);

    tamper_committed_row(
        &path,
        TableId::Meta,
        &sim_meta_key("solo-mid"),
        r#""request_digest":"#,
        r#""request_digest_bad":"#,
    );
    let corrupt_replay = submit_live(
        &live_runner(&path)
            .with_reserve_before_check(true)
            .with_test_wall_boundary(TestWallBoundary::ImmediateExpiry),
        &cx,
        &mid_req,
    );
    assert_eq!(
        corrupt_replay.exit().code(),
        9,
        "{}",
        corrupt_replay.as_str()
    );
    assert_eq!(corrupt_replay.refusal_code(), Some("FROB-REF-990"));
    assert_meter_outcome_on_reopen(&path, &corrupt_replay, "failed");
    assert_eq!(meter_adhoc_rows(&path), 10);
}

#[test]
fn multiworld_batch_budget_expiry_before_publication_and_late_finalizer() {
    use crate::dispatch::in_process::TestWallBoundary;

    let body_3w = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":3,"seconds":"0.02","seed":"101","workers":1}"#;
    let body_3w_2workers = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":3,"seconds":"0.02","seed":"101","workers":2}"#;
    let body_2w_other = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":2,"seconds":"0.02","seed":"202","workers":1}"#;

    // 1. Late finalizer after multiworld commit preserves exit 0 + replay and yields the
    //    exact run_id and design_id for reopen absence checks below.
    let late_path = store();
    let late_req = live_sim_request(body_3w_2workers, "batch-late");
    let late_env = submit_live(
        &live_runner(&late_path).with_test_wall_boundary(TestWallBoundary::ExpireBeforeFinish),
        &DispatchCx::new(),
        &late_req,
    );
    assert_eq!(late_env.exit().code(), 0, "{}", late_env.as_str());
    let late_res = late_env.tree().get("result").unwrap();
    assert_eq!(field(late_res, "outcome"), "completed");
    assert_meter_outcome_on_reopen(&late_path, &late_env, "completed");
    assert_eq!(meter_worlds_stepped(&late_path), 30);
    assert_replay_without_charging(&late_path, "sim.run", &late_req, &late_env, 30, 1);

    let run_id = field(late_res, "run").to_owned();
    let ep_key = m0::episode_key(&run_id);
    let design_id = late_res
        .get("batch")
        .and_then(|b| b.get("rows"))
        .and_then(Tree::as_array)
        .unwrap()[0]
        .get("design_id")
        .and_then(Tree::as_str)
        .unwrap()
        .to_owned();
    let mut batch_episodes = vec![ep_key.clone()];
    for world in 0..3 {
        batch_episodes.push(format!("{run_id}/{design_id}/{world}/0"));
    }

    let path = store();
    let cx = DispatchCx::new();

    // 2. Immediate expiry (0 ticks), mid-batch expiry on tick 6 of world 0 (5 ticks), and
    //    post-staging rollback immediately before txn.commit() (30 ticks accounted once).
    for (key, body, boundary, expected_steps, expected_rows) in [
        (
            "batch-zero",
            body_3w,
            TestWallBoundary::ImmediateExpiry,
            0_i64,
            1_u64,
        ),
        (
            "batch-mid",
            body_3w,
            TestWallBoundary::ExpireAfterCancelPolls(6),
            5,
            2,
        ),
        (
            "batch-precommit",
            body_3w_2workers,
            TestWallBoundary::ExpireAfterStagingBeforeCommit,
            5 + 30,
            3,
        ),
    ] {
        let stopped = submit_live(
            &live_runner(&path).with_test_wall_boundary(boundary),
            &cx,
            &live_sim_request(body, key),
        );
        assert_budget_refusal_702(&path, &stopped);
        assert_eq!(meter_worlds_stepped(&path), expected_steps, "{key}");
        assert_eq!(meter_adhoc_rows(&path), expected_rows, "{key}");
    }

    let stopped_meta: Vec<String> = ["batch-zero", "batch-mid", "batch-precommit"]
        .into_iter()
        .map(sim_meta_key)
        .collect();
    assert_rows_absent_on_reopen(&path, &stopped_meta, &[&run_id], &batch_episodes);

    // 3. Multi-worker (workers=2) mid-batch expiry and same-key retry under expired budget
    //    stay FROB-REF-702 with exact 5 completed ticks (atomic countdown) and no partial rows;
    //    changed request completes cleanly.
    let mw_mid = submit_live(
        &live_runner(&path).with_test_wall_boundary(TestWallBoundary::ExpireAfterCancelPolls(6)),
        &cx,
        &live_sim_request(body_3w_2workers, "batch-mw-mid"),
    );
    assert_budget_refusal_702(&path, &mw_mid);
    let stepped_after_mw = meter_worlds_stepped(&path);
    assert_eq!(stepped_after_mw, 35 + 5);
    assert_eq!(meter_adhoc_rows(&path), 4);
    assert_rows_absent_on_reopen(
        &path,
        &[sim_meta_key("batch-mw-mid")],
        &[&run_id],
        &batch_episodes,
    );

    let retry_stopped = submit_live(
        &live_runner(&path).with_test_wall_boundary(TestWallBoundary::ImmediateExpiry),
        &cx,
        &live_sim_request(body_3w, "batch-mid"),
    );
    assert_budget_refusal_702(&path, &retry_stopped);
    assert_eq!(meter_worlds_stepped(&path), stepped_after_mw);
    assert_eq!(meter_adhoc_rows(&path), 5);

    let changed = submit_live(
        &live_runner(&path),
        &cx,
        &live_sim_request(body_2w_other, "batch-new-key"),
    );
    assert_eq!(changed.exit().code(), 0, "{}", changed.as_str());
    assert_eq!(
        changed
            .tree()
            .get("result")
            .and_then(|r| r.get("batch"))
            .and_then(|b| b.get("completed"))
            .and_then(Tree::as_int53),
        Some(2)
    );
    assert_meter_outcome_on_reopen(&path, &changed, "completed");
    assert_eq!(meter_worlds_stepped(&path), stepped_after_mw + 20);

    // 4. Retrying the previously budget-stopped key completes, persists aggregate + per-world
    //    episodes, replays without charging, and still detects FROB-REF-803.
    let done = submit_live(
        &live_runner(&path),
        &cx,
        &live_sim_request(body_3w, "batch-mid"),
    );
    assert_eq!(done.exit().code(), 0, "{}", done.as_str());
    assert!(done.tree().get("idempotent_replay").is_none());
    assert_eq!(
        field(done.tree().get("result").unwrap(), "outcome"),
        "completed"
    );
    assert_meter_outcome_on_reopen(&path, &done, "completed");
    let stepped_after_done = stepped_after_mw + 20 + 30;
    assert_eq!(meter_worlds_stepped(&path), stepped_after_done);
    assert_eq!(meter_adhoc_rows(&path), 7);

    {
        let ledger = m0::open(&path).unwrap();
        for key in &batch_episodes {
            assert!(
                ledger
                    .get_committed(TableId::Episode, key.as_bytes())
                    .unwrap()
                    .is_some(),
                "completed batch must persist `{key}`"
            );
        }
    }

    assert_replay_without_charging(
        &path,
        "sim.run",
        &live_sim_request(body_3w_2workers, "batch-mid"),
        &done,
        stepped_after_done,
        7,
    );

    let conflict = submit_live(
        &live_runner(&path),
        &cx,
        &live_sim_request(body_2w_other, "batch-mid"),
    );
    assert_eq!(conflict.exit().code(), 7, "{}", conflict.as_str());
    assert_eq!(conflict.refusal_code(), Some("FROB-REF-803"));
    assert_eq!(meter_worlds_stepped(&path), stepped_after_done);
    assert_eq!(meter_adhoc_rows(&path), 7);
}

#[test]
fn caller_cancel_deadline_precedence_and_completed_final_chunk() {
    use crate::dispatch::in_process::{TestCallerStop, TestWallBoundary};
    use std::time::{Duration, Instant};

    let solo_2chunk = r#"{"design":"g1","tier":"referee","seconds":"257/480","seed":"0"}"#;
    let solo_1chunk = r#"{"design":"g1","tier":"referee","seconds":"1/480","seed":"0"}"#;
    let scene_1chunk =
        r#"{"design":"quadruped-12","hold":"home","tier":"referee","seconds":"0.02","seed":"1"}"#;
    let batch_body = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":3,"seconds":"0.02","seed":"101","workers":1}"#;

    // 1. Explicit caller cancel and deterministic earlier caller deadline (zero sleeps)
    //    stay cancelled (exit 2, meter "cancelled"), never FROB-REF-702, including under
    //    a late finalizer; an uncancelled racing replay settles its own meter row as "completed".
    let mut solo_2chunk_run_id = String::new();
    for (label, body, stop, expected_steps, late_finalizer) in [
        (
            "solo-cancel",
            solo_2chunk,
            TestCallerStop::CancelAfterAdmit,
            256_i64,
            false,
        ),
        (
            "solo-cancel-late-finish",
            solo_2chunk,
            TestCallerStop::CancelAfterAdmit,
            256_i64,
            true,
        ),
        (
            "solo-caller-deadline",
            solo_2chunk,
            TestCallerStop::ExpireCallerDeadlineAfterAdmit,
            256_i64,
            false,
        ),
        (
            "batch-cancel",
            batch_body,
            TestCallerStop::CancelAfterAdmit,
            0_i64,
            false,
        ),
        (
            "batch-cancel-late-finish",
            batch_body,
            TestCallerStop::CancelAfterAdmit,
            0_i64,
            true,
        ),
        (
            "batch-caller-deadline",
            batch_body,
            TestCallerStop::ExpireCallerDeadlineAfterAdmit,
            0_i64,
            false,
        ),
    ] {
        let path = store();
        let req = live_sim_request(body, label);
        let mut runner = live_runner(&path).with_test_caller_stop(stop);
        if late_finalizer {
            runner = runner.with_test_wall_boundary(TestWallBoundary::ExpireBeforeFinish);
        }
        let env = submit_live(&runner, &DispatchCx::new(), &req);
        assert_eq!(env.exit().code(), 2, "{label}: {}", env.as_str());
        assert_eq!(env.refusal_code(), None, "{label}");
        let res = env.tree().get("result").expect("cancelled result present");
        assert_eq!(field(res, "outcome"), "cancelled", "{label}");
        assert_meter_outcome_on_reopen(&path, &env, "cancelled");
        assert_eq!(meter_worlds_stepped(&path), expected_steps, "{label}");

        let run_id = field(res, "run");
        let mut absent_episodes = vec![m0::episode_key(run_id)];
        if let Some(rows) = res
            .get("batch")
            .and_then(|b| b.get("rows"))
            .and_then(Tree::as_array)
        {
            assert_eq!(rows.len(), 3, "{label}");
            for (expected_world, row) in rows.iter().enumerate() {
                let design_id = field(row, "design_id");
                let world = row.get("world").and_then(Tree::as_int53).unwrap();
                assert_eq!(world, expected_world as i64, "{label}");
                assert_eq!(field(row, "status"), "cancelled", "{label}");
                assert_eq!(
                    row.get("steps").and_then(Tree::as_int53),
                    Some(0),
                    "{label}"
                );
                assert_eq!(
                    row.get("initial_digest"),
                    row.get("terminal_digest"),
                    "{label}: caller cancel must preserve initial/terminal digest parity"
                );
                absent_episodes.push(format!("{run_id}/{design_id}/{world}/0"));
            }
        }
        assert_rows_absent_on_reopen(&path, &[], &[], &absent_episodes);
        assert_replay_without_charging(&path, "sim.run", &req, &env, expected_steps, 1);

        if label == "solo-cancel" {
            solo_2chunk_run_id = run_id.to_owned();
            // An uncancelled racing caller that was already admitted and hits the committed
            // cancelled receipt returns that exit-2 replay and settles its own meter row
            // as "completed" (even under a late finalizer), never "cancelled" or 702.
            let raced = submit_live(
                &live_runner(&path)
                    .with_reserve_before_check(true)
                    .with_test_wall_boundary(TestWallBoundary::ExpireBeforeFinish),
                &DispatchCx::new(),
                &req,
            );
            assert_eq!(raced.exit().code(), 2, "{}", raced.as_str());
            assert_eq!(
                raced.tree().get("idempotent_replay"),
                Some(&Tree::Bool(true))
            );
            assert_eq!(raced.tree().get("result"), Some(res));
            assert_meter_outcome_on_reopen(&path, &raced, "completed");
            assert_eq!(meter_worlds_stepped(&path), expected_steps);
            assert_eq!(meter_adhoc_rows(&path), 2);
        }
    }

    // 2. Fully completed final chunk: when cancellation arrives during/after the last chunk
    //    so all requested steps finished, preserve "completed" + TableId::Episode + meter
    //    "completed" (do not downgrade to "cancelled").
    for (label, body, expected_steps, require_exit_zero) in [
        ("g1-1chunk-cancel", solo_1chunk, 1_i64, false),
        ("scene-1chunk-cancel", scene_1chunk, 10_i64, true),
    ] {
        let path = store();
        let req = live_sim_request(body, label);
        let env = submit_live(
            &live_runner(&path)
                .with_test_caller_stop(TestCallerStop::CancelAfterAdmit)
                .with_test_wall_boundary(TestWallBoundary::ExpireBeforeFinish),
            &DispatchCx::new(),
            &req,
        );
        assert_eq!(env.tree().get("ok"), Some(&Tree::Bool(true)), "{label}");
        if require_exit_zero {
            assert_eq!(env.exit().code(), 0, "{label}: {}", env.as_str());
        }
        assert_no_cancelled_finding(&env);
        let res = env.tree().get("result").expect("completed result present");
        assert_eq!(field(res, "outcome"), "completed", "{label}");
        assert_eq!(
            res.get("steps").and_then(Tree::as_int53),
            Some(expected_steps),
            "{label}"
        );
        assert_meter_outcome_on_reopen(&path, &env, "completed");
        assert_eq!(meter_worlds_stepped(&path), expected_steps, "{label}");
        let run_id = field(res, "run");
        assert!(
            m0::open(&path)
                .unwrap()
                .get_committed(TableId::Episode, m0::episode_key(run_id).as_bytes())
                .unwrap()
                .is_some(),
            "{label}: fully completed final chunk must write TableId::Episode"
        );
        assert_replay_without_charging(&path, "sim.run", &req, &env, expected_steps, 1);
    }

    // 3. Precedence: if the admission wall limit expires BEFORE txn.commit() even on a
    //    caller-cancelled run, the staged cancel receipt rolls back -> FROB-REF-702 exit 4
    //    with no Meta, Run, or Episode rows and exact single stepped accounting.
    {
        let path = store();
        let env = submit_live(
            &live_runner(&path)
                .with_test_caller_stop(TestCallerStop::CancelAfterAdmit)
                .with_test_wall_boundary(TestWallBoundary::ExpireAfterStagingBeforeCommit),
            &DispatchCx::new(),
            &live_sim_request(solo_2chunk, "cancel-then-precommit-expiry"),
        );
        assert_budget_refusal_702(&path, &env);
        assert_eq!(meter_worlds_stepped(&path), 256);
        assert_rows_absent_on_reopen(
            &path,
            &[sim_meta_key("cancel-then-precommit-expiry")],
            &[&solo_2chunk_run_id],
            &[m0::episode_key(&solo_2chunk_run_id)],
        );
    }

    // 4. Conversely, when a caller supplies a LATER deadline than the admitted wall limit,
    //    expiry of the admitted wall limit refuses with FROB-REF-702 exit 4 and publishes nothing.
    for (label, body, boundary, expected_steps) in [
        (
            "solo-admission-beats-later-caller-deadline",
            solo_2chunk,
            TestWallBoundary::ExpireAfterCancelPolls(1),
            256_i64,
        ),
        (
            "batch-admission-beats-later-caller-deadline",
            batch_body,
            TestWallBoundary::ImmediateExpiry,
            0_i64,
        ),
    ] {
        let path = store();
        let cx = DispatchCx::with_deadline(Instant::now() + Duration::from_secs(600));
        let env = submit_live(
            &live_runner(&path).with_test_wall_boundary(boundary),
            &cx,
            &live_sim_request(body, label),
        );
        assert_budget_refusal_702(&path, &env);
        assert_eq!(meter_worlds_stepped(&path), expected_steps, "{label}");
        assert_rows_absent_on_reopen(&path, &[sim_meta_key(label)], &[], &[]);
    }
}

#[test]
fn solo_scene_and_delegated_control_paths_distinguish_budget_stops_from_faults() {
    use crate::dispatch::in_process::{TestCallerStop, TestWallBoundary};

    // 1. Contact scene path (`scene.rs`): 260 steps = 2 chunks (256 + 4).
    let scene_body =
        r#"{"design":"quadruped-12","hold":"home","tier":"referee","seconds":"0.52","seed":"5"}"#;
    let scene_late_path = store();
    let scene_late_req = live_sim_request(scene_body, "scene-late");
    let scene_late = submit_live(
        &live_runner(&scene_late_path)
            .with_test_wall_boundary(TestWallBoundary::ExpireBeforeFinish),
        &DispatchCx::new(),
        &scene_late_req,
    );
    assert_eq!(scene_late.exit().code(), 0, "{}", scene_late.as_str());
    assert_meter_outcome_on_reopen(&scene_late_path, &scene_late, "completed");
    assert_replay_without_charging(
        &scene_late_path,
        "sim.run",
        &scene_late_req,
        &scene_late,
        260,
        1,
    );
    let scene_run_id = field(scene_late.tree().get("result").unwrap(), "run").to_owned();
    let scene_ep_key = m0::episode_key(&scene_run_id);

    let scene_path = store();
    let cx = DispatchCx::new();
    let scene_stop = submit_live(
        &live_runner(&scene_path)
            .with_test_wall_boundary(TestWallBoundary::ExpireAfterCancelPolls(1)),
        &cx,
        &live_sim_request(scene_body, "scene-k"),
    );
    assert_budget_refusal_702(&scene_path, &scene_stop);
    assert_eq!(meter_worlds_stepped(&scene_path), 256);

    let scene_rollback = submit_live(
        &live_runner(&scene_path)
            .with_test_wall_boundary(TestWallBoundary::ExpireAfterStagingBeforeCommit),
        &cx,
        &live_sim_request(scene_body, "scene-rollback"),
    );
    assert_budget_refusal_702(&scene_path, &scene_rollback);
    assert_eq!(meter_worlds_stepped(&scene_path), 256 + 260);
    assert_rows_absent_on_reopen(
        &scene_path,
        &[sim_meta_key("scene-k"), sim_meta_key("scene-rollback")],
        &[&scene_run_id],
        &[scene_ep_key],
    );

    let scene_req = live_sim_request(scene_body, "scene-k");
    let scene_ok = submit_live(&live_runner(&scene_path), &cx, &scene_req);
    assert_eq!(scene_ok.exit().code(), 0, "{}", scene_ok.as_str());
    assert!(scene_ok.tree().get("idempotent_replay").is_none());
    assert_meter_outcome_on_reopen(&scene_path, &scene_ok, "completed");
    assert_eq!(meter_worlds_stepped(&scene_path), 256 + 260 + 260);
    assert_replay_without_charging(
        &scene_path,
        "sim.run",
        &scene_req,
        &scene_ok,
        256 + 260 + 260,
        3,
    );

    // 2. Delegated single-world `sim.run` path (`control/run.rs`): late commit vs rollback.
    let fixture_body = r#"{"design":"two-latch","controller":"fixture:latch-in-law","task":"two-latch","tier":"referee","seconds":"1","seed":"73","worlds":1}"#;
    let fix_late_path = store();
    let fix_late_req = live_sim_request(fixture_body, "fix-late");
    let fix_late = submit_live(
        &live_runner(&fix_late_path).with_test_wall_boundary(TestWallBoundary::ExpireBeforeFinish),
        &cx,
        &fix_late_req,
    );
    assert_eq!(fix_late.exit().code(), 0, "{}", fix_late.as_str());
    assert_meter_outcome_on_reopen(&fix_late_path, &fix_late, "completed");
    assert_replay_without_charging(&fix_late_path, "sim.run", &fix_late_req, &fix_late, 1, 1);
    let fix_run_id = field(fix_late.tree().get("result").unwrap(), "run").to_owned();
    let fix_ep_key = format!("{fix_run_id}/0/0");

    let fixture_path = store();
    let fix_req = live_sim_request(fixture_body, "fix-k");
    let fix_stop = submit_live(
        &live_runner(&fixture_path)
            .with_test_wall_boundary(TestWallBoundary::ExpireAfterStagingBeforeCommit),
        &cx,
        &fix_req,
    );
    assert_budget_refusal_702(&fixture_path, &fix_stop);
    assert_eq!(meter_worlds_stepped(&fixture_path), 1);
    assert_rows_absent_on_reopen(
        &fixture_path,
        &[sim_meta_key("fix-k")],
        &[&fix_run_id],
        &[fix_ep_key],
    );

    let fix_ok = submit_live(&live_runner(&fixture_path), &cx, &fix_req);
    assert_eq!(fix_ok.exit().code(), 0, "{}", fix_ok.as_str());
    assert_meter_outcome_on_reopen(&fixture_path, &fix_ok, "completed");
    assert_replay_without_charging(&fixture_path, "sim.run", &fix_req, &fix_ok, 2, 2);

    // 3. Shared delegated multiworld `eval.run` path (`control/run.rs` + `control/episodes.rs`):
    //    mid-evaluation stop accounts completed worlds (2 of 4), post-staging rollback discards
    //    all 4 worlds while accounting once, and real faults / caller cancels are never masked
    //    as FROB-REF-702 under late timeout.
    let eval_body = r#"{"design":"two-latch","controller":"fixture:latch-in-law","task":"two-latch","tier":"referee","worlds":4,"run_seed":"1"}"#;
    let eval_late_path = store();
    let eval_late_req = live_request("eval.run", eval_body, "eval-late");
    let eval_late = submit_live(
        &live_runner_for("eval.run", &eval_late_path)
            .with_test_wall_boundary(TestWallBoundary::ExpireBeforeFinish),
        &cx,
        &eval_late_req,
    );
    assert_eq!(eval_late.exit().code(), 0, "{}", eval_late.as_str());
    assert_meter_outcome_on_reopen(&eval_late_path, &eval_late, "completed");
    assert_replay_without_charging(
        &eval_late_path,
        "eval.run",
        &eval_late_req,
        &eval_late,
        4,
        1,
    );
    let eval_run_id = field(eval_late.tree().get("result").unwrap(), "run").to_owned();
    let eval_episodes: Vec<String> = (0..4).map(|w| format!("{eval_run_id}/{w}/0")).collect();

    let eval_path = store();
    let eval_mid = submit_live(
        &live_runner_for("eval.run", &eval_path)
            .with_test_wall_boundary(TestWallBoundary::ExpireAfterCancelPolls(3)),
        &cx,
        &live_request("eval.run", eval_body, "eval-mid"),
    );
    assert_budget_refusal_702(&eval_path, &eval_mid);
    // Worlds 0 and 1 completed before poll 3 expired at world 2.
    assert_eq!(meter_worlds_stepped(&eval_path), 2);

    let eval_precommit = submit_live(
        &live_runner_for("eval.run", &eval_path)
            .with_test_wall_boundary(TestWallBoundary::ExpireAfterStagingBeforeCommit),
        &cx,
        &live_request("eval.run", eval_body, "eval-precommit"),
    );
    assert_budget_refusal_702(&eval_path, &eval_precommit);
    assert_eq!(meter_worlds_stepped(&eval_path), 2 + 4);
    assert_rows_absent_on_reopen(
        &eval_path,
        &[eval_meta_key("eval-mid"), eval_meta_key("eval-precommit")],
        &[&eval_run_id],
        &eval_episodes,
    );

    // Caller cancel on delegated eval.run stays a fault (exit 9, meter "failed") even if the
    // admission wall limit expires before finish, and publishes no partial rows.
    let eval_cancel = submit_live(
        &live_runner_for("eval.run", &eval_path)
            .with_test_caller_stop(TestCallerStop::CancelAfterAdmit)
            .with_test_wall_boundary(TestWallBoundary::ExpireBeforeFinish),
        &DispatchCx::new(),
        &live_request("eval.run", eval_body, "eval-cancel"),
    );
    assert_eq!(eval_cancel.exit().code(), 9, "{}", eval_cancel.as_str());
    assert_eq!(eval_cancel.refusal_code(), Some("FROB-REF-990"));
    assert_meter_outcome_on_reopen(&eval_path, &eval_cancel, "failed");
    assert_rows_absent_on_reopen(
        &eval_path,
        &[eval_meta_key("eval-cancel")],
        &[&eval_run_id],
        &eval_episodes,
    );

    let eval_ok_req = live_request("eval.run", eval_body, "eval-mid");
    let eval_ok = submit_live(&live_runner_for("eval.run", &eval_path), &cx, &eval_ok_req);
    assert_eq!(eval_ok.exit().code(), 0, "{}", eval_ok.as_str());
    assert_meter_outcome_on_reopen(&eval_path, &eval_ok, "completed");
    assert_eq!(meter_worlds_stepped(&eval_path), 2 + 4 + 4);
    assert_replay_without_charging(&eval_path, "eval.run", &eval_ok_req, &eval_ok, 10, 4);

    // Real fault after delegated multiworld evaluation (persist mismatch) must stay exit 9
    // FROB-REF-990 with meter "failed" even under a late finalizer, never masked as 702.
    tamper_committed_row(
        &eval_path,
        TableId::Run,
        &eval_run_id,
        r#""state":"completed""#,
        r#""state":"tampered""#,
    );
    let persist_fault = submit_live(
        &live_runner_for("eval.run", &eval_path)
            .with_test_wall_boundary(TestWallBoundary::ExpireBeforeFinish),
        &cx,
        &live_request("eval.run", eval_body, "eval-persist-fault"),
    );
    assert_eq!(persist_fault.exit().code(), 9, "{}", persist_fault.as_str());
    assert_eq!(persist_fault.refusal_code(), Some("FROB-REF-990"));
    assert_meter_outcome_on_reopen(&eval_path, &persist_fault, "failed");

    // Corrupt Meta receipt under already-expired admission also preserves FROB-REF-990.
    tamper_committed_row(
        &eval_path,
        TableId::Meta,
        &eval_meta_key("eval-mid"),
        r#""successes":4"#,
        r#""successes":3"#,
    );
    let corrupt_eval = submit_live(
        &live_runner_for("eval.run", &eval_path)
            .with_reserve_before_check(true)
            .with_test_wall_boundary(TestWallBoundary::ImmediateExpiry),
        &cx,
        &eval_ok_req,
    );
    assert_eq!(corrupt_eval.exit().code(), 9, "{}", corrupt_eval.as_str());
    assert_eq!(corrupt_eval.refusal_code(), Some("FROB-REF-990"));
    assert_meter_outcome_on_reopen(&eval_path, &corrupt_eval, "failed");
}

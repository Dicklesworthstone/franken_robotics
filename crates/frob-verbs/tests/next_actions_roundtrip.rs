#![deny(unsafe_code)]
#![cfg(feature = "handlers")]

//! Owned integration & negative-control test suite for `RCB-13` (Agent-Ergonomic
//! `next_actions[]` & refusal-repair mechanical round-trip contract + 5-axis `frob doctor`).

use std::collections::BTreeMap;

use frob_verbs::dispatch::{
    Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
};
use frob_verbs::envelope::{Tree, embedded_registry};
use frob_verbs::handlers::handler_table;
use frob_verbs::registry::{VERBS, lookup, lookup_input_schema};

fn dispatch_in_process(verb: &str, args: Tree) -> Tree {
    let registry = embedded_registry().expect("embedded refusal registry");
    let mut schemas = BTreeMap::new();
    if let Some(entry) = lookup(verb)
        && let Some(raw) = lookup_input_schema(entry.name)
    {
        let merged = entry
            .input_schema_with_common_fields_json(raw)
            .expect("merged schema");
        schemas.insert(
            entry.name.to_owned(),
            InputSchema::compile_for(entry, &merged, registry).expect("compile schema"),
        );
    }
    let pipeline = Pipeline::new(VERBS.to_vec(), schemas, registry.clone());
    let req = Request::new(verb, args);
    if let Some(refused) = pipeline
        .validate_request(&req)
        .expect("validate_request")
        .err()
    {
        return Tree::parse(refused.as_bytes()).expect("parse refused wire envelope");
    }
    let cx = DispatchCx::new();
    let mut stream = InProcess::new(pipeline, handler_table())
        .submit(&cx, &req)
        .expect("in-process submit");
    while let Some(frame) = stream.next_frame(&cx).expect("next_frame") {
        if let Frame::Envelope(answer) = frame {
            return Tree::parse(answer.as_bytes()).expect("parse wire envelope");
        }
    }
    panic!("no final envelope emitted for `{verb}`");
}

#[test]
fn doctor_reports_all_five_operational_health_axes_with_executable_repairs() {
    let env = dispatch_in_process("doctor", Tree::Obj(vec![]));
    assert_eq!(env.get("exit").and_then(Tree::as_int53), Some(0));
    let result = env.get("result").expect("doctor result");

    for axis in [
        "stack_receipt",
        "stack_lock",
        "sibling_canary",
        "mujoco_oracle",
        "envelope_class",
        "linked_verbs_ratio",
    ] {
        let sec = result
            .get(axis)
            .unwrap_or_else(|| panic!("doctor missing section `{axis}`"));
        assert_eq!(sec.get("status").and_then(Tree::as_str), Some("ok"));
        if axis != "stack_receipt" {
            let repairs = sec
                .get("repairs")
                .and_then(Tree::as_array)
                .unwrap_or_else(|| panic!("doctor axis `{axis}` missing repairs[]"));
            assert!(!repairs.is_empty());
            for r in repairs {
                let cmd = r.as_str().expect("repair string");
                assert!(
                    cmd.starts_with("frob "),
                    "repair `{cmd}` must start with `frob `"
                );
                assert!(!cmd.contains("--idempotency-key"));
                assert!(!cmd.contains("--op "));
                assert!(!cmd.contains("--wait-ms"));
            }
        }
    }
}

#[test]
fn refusal_registry_covers_704_and_all_verb_examples_obey_convention_16() {
    let reg = embedded_registry().expect("embedded refusal registry");
    let r704 = reg
        .lookup("FROB-REF-704", "rcb-13-roundtrip")
        .expect("FROB-REF-704 must be registered");
    assert!(!r704.meaning.is_empty());

    // Every registered verb example must begin with `frob ` and contain zero retired C16 flags.
    let table = handler_table();
    let mut linked_count = 0usize;
    for entry in &VERBS {
        if table.contains(entry.name) {
            linked_count += 1;
        }
        for ex in entry.examples {
            assert!(
                ex.starts_with("frob "),
                "verb `{}` example `{ex}` does not start with `frob `",
                entry.name
            );
            for retired in ["--idempotency-key", "--wait-ms"] {
                assert!(
                    !ex.contains(retired),
                    "verb `{}` example `{ex}` uses retired Convention-16 flag `{retired}`",
                    entry.name
                );
            }
        }
    }
    assert!(
        linked_count >= 20,
        "expected >= 20 linked verbs, got {linked_count}"
    );

    // Unknown verb returns structured refusal with non-empty repairs[]
    let bad_env = dispatch_in_process("doctr", Tree::Obj(vec![]));
    assert_ne!(bad_env.get("exit").and_then(Tree::as_int53), Some(0));
    let repairs = bad_env
        .get("refusal")
        .and_then(|r| r.get("repairs"))
        .and_then(Tree::as_array)
        .expect("refusal repairs[]");
    assert!(!repairs.is_empty());
}

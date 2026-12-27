#[path = "../src/grammar.rs"]
mod grammar;

use std::{
    process::{Command, Output},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use frob_core::registry::refusal_allocations::{
    AllocationLedger, EMBEDDED_REFUSAL_ALLOCATIONS_TOML, validate_ledger_and_interims,
};
use frob_verbs::{
    dispatch::{
        Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request, SessionAuth,
        fixture::SYNTHETIC_VERBS, rpc::RpcServerHandle,
    },
    envelope::{HandlerFault, Schema, Tree, check_stream, embedded_registry},
    operator::doctor::{DoctorSection, SectionReport},
    registry::{Action, Kind, Scope, VERBS, lookup},
};

fn call(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_frob"))
        .env_remove("FROB_DISPATCH")
        .env_remove("FROB_SESSION")
        .args(args)
        .output()
        .expect("run the built CLI")
}

fn checked(out: &Output, exit: u8) -> Tree {
    assert_eq!(out.status.code(), Some(i32::from(exit)), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let answer = check_stream(&out.stdout).expect("exactly one validated terminal envelope");
    assert_eq!(answer.envelope.exit().code(), exit);
    answer.envelope.tree().clone()
}

fn sim_refusal(args: &[&str], exit: u8, code: &str, pointer: &str) {
    let store = std::env::temp_dir().join(format!(
        "frob-cli-bd024-{}-{}.db",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_frob"))
        .env_clear()
        .env("FROB_STORE", &store)
        .args(["sim", "run", "g1", "--key", "refusal", "--json"])
        .args(args)
        .output()
        .unwrap();
    let envelope = checked(&output, exit);
    let refusal = envelope.get("refusal").unwrap();
    assert_eq!(refusal.get("code").and_then(Tree::as_str), Some(code));
    assert_eq!(refusal.get("pointer").and_then(Tree::as_str), Some(pointer));
    assert!(!store.exists());
}

#[test]
fn tier_not_implemented_724() {
    for tier in ["gpu-metal", "gpu-cuda"] {
        sim_refusal(&["--tier", tier], 5, "FROB-REF-724", "/tier");
    }
    sim_refusal(
        &["--tier", "referee", "--worlds", "2"],
        5,
        "FROB-REF-724",
        "/worlds",
    );
}

#[test]
fn batch_workers_are_a_bounded_cpu_only_operator_input() {
    #[cfg(not(feature = "referee"))]
    sim_refusal(
        &["--tier", "batch-cpu"],
        5,
        "FROB-REF-790",
        "foundation/referee/compiled",
    );
    #[cfg(feature = "referee")]
    sim_refusal(
        &["--tier", "batch-cpu", "--workers", "9"],
        4,
        "FROB-REF-761",
        "/workers",
    );
}

#[test]
fn tier_misspelt_802() {
    sim_refusal(&["--tier", "refere"], 3, "FROB-REF-802", "/tier");
}

#[test]
fn unknown_flag_802() {
    sim_refusal(
        &["--tier", "referee", "--fixture", "g1"],
        3,
        "FROB-REF-802",
        "/fixture",
    );
}

#[cfg(feature = "referee")]
#[test]
fn invalid_seconds_and_seed_802() {
    for seconds in ["0", "0.01"] {
        sim_refusal(
            &["--tier", "referee", "--seconds", seconds],
            3,
            "FROB-REF-802",
            "/seconds",
        );
    }
    sim_refusal(
        &["--tier", "referee", "--seed", "18446744073709551616"],
        3,
        "FROB-REF-802",
        "/seed",
    );
}

#[cfg(not(feature = "referee"))]
#[test]
fn missing_referee_group_790() {
    sim_refusal(
        &["--tier", "referee"],
        5,
        "FROB-REF-790",
        "foundation/referee/compiled",
    );
}

#[test]
fn doctor_reports_compiled_stack_receipt_and_lock() {
    let out = call(&["doctor", "--section", "stack_receipt", "--json"]);
    let envelope = checked(&out, 0);
    let result = envelope.get("result").unwrap();
    let stack = result.get("stack_receipt").unwrap();
    for (field, prefix, contents) in [
        ("receipt", "sr", include_str!("../../../receipts/HEAD")),
        ("lock", "sl", include_str!("../../../receipts/LOCK_DIGEST")),
    ] {
        let expected = format!("{prefix}:{}", contents.trim());
        assert_eq!(
            stack.get(field).and_then(Tree::as_str),
            Some(expected.as_str())
        );
    }
    assert_eq!(result.as_object().unwrap().len(), 1);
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

    let schema_env = checked(&call(&["schema", "doctor", "--out", "--json"]), 0);
    let published_out = schema_env
        .get("result")
        .and_then(|r| r.get("schema"))
        .expect("frob schema doctor --out returns /result/schema")
        .clone();
    let out_schema = Schema::compile(published_out).expect("compile published doctor out schema");

    let help_env = checked(&call(&["doctor", "--help", "--json"]), 0);
    let published_envelope = help_env
        .get("result")
        .and_then(|r| r.get("output_schema"))
        .expect("frob doctor --help returns /result/output_schema")
        .clone();
    let env_schema =
        Schema::compile(published_envelope).expect("compile published doctor envelope schema");

    let full_env = checked(&call(&["doctor", "--json"]), 0);
    env_schema
        .validate(&full_env)
        .expect("full doctor envelope validates against published envelope schema");
    let full_result = full_env.get("result").expect("full doctor result");
    out_schema
        .validate(full_result)
        .expect("full doctor result validates against published output schema");
    let actual_sections: Vec<&str> = full_result
        .as_object()
        .expect("doctor result object")
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(actual_sections, SECTIONS);

    for section in SECTIONS {
        let single_env = checked(&call(&["doctor", "--section", section, "--json"]), 0);
        env_schema
            .validate(&single_env)
            .unwrap_or_else(|e| panic!("doctor --section {section} envelope failed schema: {e:?}"));
        let single_result = single_env.get("result").expect("section result");
        out_schema
            .validate(single_result)
            .unwrap_or_else(|e| panic!("doctor --section {section} result failed schema: {e:?}"));
        assert_eq!(single_result.as_object().unwrap().len(), 1);
        assert!(single_result.get(section).is_some());

        // Negative control: renaming one key inside the section object must fail validation.
        let mut mutated = single_result.clone();
        if let Tree::Obj(top) = &mut mutated
            && let Some((_, Tree::Obj(inner))) = top.iter_mut().find(|(k, _)| k == section)
        {
            inner[0].0.push_str("_renamed");
        }
        assert!(
            out_schema.validate(&mutated).is_err(),
            "renamed key inside doctor section `{section}` must fail published schema"
        );
    }

    // Negative control: renaming a top-level section key must fail validation.
    let mut renamed_top = full_result.clone();
    if let Tree::Obj(top) = &mut renamed_top {
        top[0].0.push_str("_renamed");
    }
    assert!(
        out_schema.validate(&renamed_top).is_err(),
        "renamed top-level doctor section key must fail published schema"
    );
    assert!(
        out_schema.validate(&Tree::Obj(Vec::new())).is_err(),
        "empty doctor result must fail minProperties"
    );
}

#[test]
fn refusal_802_unknown_flag_and_section() {
    for (args, pointer) in [
        (&["doctor", "--sektion", "stack"][..], "/sektion"),
        (&["doctor", "--section", "kernelz"][..], "/section"),
        (&["schema", "--refusals", "--verbs"][..], "/args"),
    ] {
        let out = call(&[args, &["--json"]].concat());
        let envelope = checked(&out, 3);
        let refusal = envelope.get("refusal").unwrap();
        assert_eq!(
            refusal.get("code").and_then(Tree::as_str),
            Some("FROB-REF-802")
        );
        assert_eq!(refusal.get("pointer").and_then(Tree::as_str), Some(pointer));
        assert_eq!(call(args).status.code(), Some(3));
    }
}

#[test]
fn refusal_801_unknown_and_empty_command() {
    for args in [&["dezign", "check"][..], &[][..]] {
        let out = call(&[args, &["--json"]].concat());
        let envelope = checked(&out, 3);
        let refusal = envelope.get("refusal").unwrap();
        assert_eq!(
            refusal.get("code").and_then(Tree::as_str),
            Some("FROB-REF-801")
        );
        if args.is_empty() {
            let actions = envelope
                .get("next_actions")
                .and_then(Tree::as_array)
                .unwrap();
            assert_eq!(
                actions[0].get("command").and_then(Tree::as_str),
                Some("frob robot-docs")
            );
        }
        assert_eq!(call(args).status.code(), Some(3));
    }
}

#[test]
fn schema_positional_verb_equals_flag() {
    let named = call(&["schema", "--verb", "doctor", "--out", "--json"]);
    let positional = call(&["schema", "doctor", "--out", "--json"]);
    assert_eq!(named.stdout, positional.stdout);
    let envelope = checked(&named, 0);
    let result = envelope.get("result").unwrap();
    assert_eq!(
        result
            .get("schema")
            .unwrap()
            .get("$id")
            .and_then(Tree::as_str),
        Some("frob.doctor.out/1")
    );
    for selector in ["frob.envelope/1", "doctor"] {
        checked(&call(&["schema", selector, "--json"]), 0);
    }
}

#[test]
fn schema_bare_equals_refusals() {
    let named = call(&["schema", "--refusals", "--json"]);
    let bare = call(&["--json", "schema"]);
    assert_eq!(named.stdout, bare.stdout);
    let result = checked(&bare, 0);
    let rows = result
        .get("result")
        .unwrap()
        .get("refusals")
        .and_then(Tree::as_array)
        .unwrap();
    assert_eq!(
        rows.len(),
        frob_verbs::envelope::embedded_registry()
            .unwrap()
            .rows()
            .len()
    );
    // Beside the table, the interim list of N35-33 rule 7: one row per unsettled request of the
    // allocation ledger, with `none` when the request has no interim code (BD-022, form 2).
    let ledger =
        AllocationLedger::from_bytes(EMBEDDED_REFUSAL_ALLOCATIONS_TOML.as_bytes()).unwrap();
    let expected = validate_ledger_and_interims(embedded_registry().unwrap(), &ledger).unwrap();
    let served = result
        .get("result")
        .unwrap()
        .get("interims")
        .and_then(Tree::as_array)
        .unwrap();
    assert!(!expected.is_empty(), "the ledger has unsettled requests");
    assert_eq!(served.len(), expected.len());
    for (row, entry) in served.iter().zip(&expected) {
        assert!(matches!(entry.status.as_str(), "requested" | "held"));
        assert_eq!(row.as_object().unwrap().len(), 6, "{row:?}");
        let field = |key: &str| row.get(key).and_then(Tree::as_str);
        assert_eq!(field("request"), Some(entry.slug.as_str()));
        assert_eq!(field("detail"), Some(entry.detail.as_str()));
        assert_eq!(field("pointer"), Some(entry.pointer.as_str()));
        assert_eq!(field("owner"), Some(entry.owner.as_str()));
        assert_eq!(field("status"), Some(entry.status.as_str()));
        let interim = row.get("interim").unwrap();
        match entry.codes.as_slice() {
            [] => assert_eq!(interim.as_str(), Some("none")),
            [code] => assert_eq!(interim.as_str(), Some(code.as_str())),
            codes => {
                let listed: Vec<_> = interim
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(Tree::as_str)
                    .collect();
                assert_eq!(
                    listed,
                    codes.iter().map(|c| Some(c.as_str())).collect::<Vec<_>>()
                );
            }
        }
    }
}

#[test]
fn help_json_matches_derived_input_and_refusals() {
    let out = checked(&call(&["doctor", "--help", "--json"]), 0);
    let result = out.get("result").unwrap();
    let entry = lookup("doctor").unwrap();
    let raw = frob_verbs::registry::lookup_schema(entry.input_schema.as_str()).unwrap();
    let derived = entry.input_schema_with_common_fields_json(raw).unwrap();
    assert!(
        result
            .get("input_schema")
            .unwrap()
            .same_value(&Tree::parse(derived.as_bytes()).unwrap())
    );
    let reg = frob_verbs::envelope::embedded_registry().unwrap();
    let refusals = result.get("refusals").and_then(Tree::as_array).unwrap();
    let expected = entry.all_refusals_with(raw, reg);
    assert!(!expected.is_empty());
    assert_eq!(refusals.len(), expected.len());
    for (actual, expected) in refusals.iter().zip(expected) {
        assert_eq!(
            actual.get("code").and_then(Tree::as_str),
            Some(expected.code_str().as_str())
        );
        assert_eq!(
            actual.get("source").and_then(Tree::as_str),
            Some(expected.source.to_string().as_str())
        );
    }
}

#[test]
fn robot_docs_and_capabilities_cover_the_registry() {
    let docs = call(&["robot-docs", "--json"]);
    assert_eq!(docs.stdout, call(&["--json", "robot-docs"]).stdout);
    let docs = checked(&docs, 0);
    let capabilities = checked(&call(&["capabilities", "--json"]), 0);
    let arithmetic = capabilities
        .get("result")
        .unwrap()
        .get("exact_arithmetic")
        .unwrap();
    let field = arithmetic.get("cyclotomic").unwrap();
    assert_eq!(
        field.get("route").and_then(Tree::as_str),
        Some("rational-cyclotomic")
    );
    assert_eq!(
        field.get("max_rotation_order").and_then(Tree::as_int53),
        Some(12)
    );
    assert_eq!(
        field.get("coefficient_bits").and_then(Tree::as_int53),
        Some(4096)
    );
    assert_eq!(
        arithmetic
            .get("characters")
            .unwrap()
            .get("coefficient_bits")
            .and_then(Tree::as_int53),
        Some(63)
    );
    let filtered = checked(&call(&["capabilities", "--verb", "doctor", "--json"]), 0);
    assert!(
        filtered
            .get("result")
            .unwrap()
            .get("exact_arithmetic")
            .is_none()
    );
    let docs = docs
        .get("result")
        .unwrap()
        .get("verbs")
        .and_then(Tree::as_array)
        .unwrap();
    let capabilities = capabilities
        .get("result")
        .unwrap()
        .get("capabilities")
        .and_then(Tree::as_array)
        .unwrap();
    assert_eq!(docs.len(), VERBS.len());
    let (frame, capabilities) = capabilities.split_last().expect("frame kernel");
    assert_eq!(
        frame.get("id").and_then(Tree::as_str),
        Some("cap:frame-typing")
    );
    assert_eq!(frame.get("crate").and_then(Tree::as_str), Some("frob-lie"));
    assert_eq!(frame.get("kind").and_then(Tree::as_str), Some("kernel"));
    assert_eq!(frame.get("tier").and_then(Tree::as_str), Some("solid"));
    assert!(
        frame
            .get("verbs")
            .and_then(Tree::as_array)
            .unwrap()
            .is_empty()
    );
    assert!(frame.get("verb").is_none());
    assert_eq!(
        frame.get("gates").and_then(Tree::as_array).unwrap(),
        &[Tree::Str("GATE-MARROW-01".into())]
    );
    let linked = frob_verbs::handlers::handler_table().contains("control.show");
    assert_eq!(frame.get("linked").and_then(Tree::as_bool), Some(linked));
    assert_eq!(
        frame.get("status").and_then(Tree::as_str),
        Some(if linked { "partial" } else { "not-in-build" })
    );
    let missing: Vec<_> = if linked { (2..=8).collect() } else { vec![1] };
    let observed: Vec<_> = frame
        .get("missing")
        .and_then(Tree::as_array)
        .unwrap()
        .iter()
        .map(|n| n.as_int53().unwrap())
        .collect();
    assert_eq!(observed, missing);
    let conditions = frame.get("conditions").and_then(Tree::as_array).unwrap();
    assert_eq!(conditions.len(), missing.len());
    for (condition, number) in conditions.iter().zip(missing) {
        assert_eq!(
            condition.get("condition").and_then(Tree::as_int53),
            Some(number)
        );
        assert_eq!(
            condition.get("status").and_then(Tree::as_str),
            Some(if linked { "not-evaluated" } else { "missing" })
        );
    }
    assert_eq!(capabilities.len(), VERBS.len());
    for ((doc, cap), entry) in docs.iter().zip(capabilities).zip(&VERBS) {
        assert_eq!(
            doc.get("entry").unwrap().get("name").and_then(Tree::as_str),
            Some(entry.name)
        );
        assert_eq!(cap.get("verb").and_then(Tree::as_str), Some(entry.name));
        let linked = frob_verbs::handlers::handler_table().contains(entry.name);
        assert_eq!(cap.get("linked").and_then(Tree::as_bool), Some(linked));
        assert_eq!(
            cap.get("status").and_then(Tree::as_str),
            Some(if linked { "partial" } else { "not-in-build" })
        );
    }
}

#[test]
fn capability_verb_filter_keeps_only_the_selected_verb() {
    let report = checked(&call(&["capabilities", "--verb", "doctor", "--json"]), 0);
    let rows = report
        .get("result")
        .unwrap()
        .get("capabilities")
        .and_then(Tree::as_array)
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("verb").and_then(Tree::as_str), Some("doctor"));
    assert!(rows[0].get("id").is_none());
}

#[test]
fn refusal_724_unlinked_verb_and_available_help() {
    // `.fmcw` replay reader is unlinked before N26a-19 and refuses FROB-REF-724 (exit 5).
    let refused = checked(
        &call(&[
            "sim",
            "replay",
            "counter.fmcw",
            "--key",
            "rp-fmcw",
            "--json",
        ]),
        5,
    );
    assert_eq!(
        refused
            .get("refusal")
            .unwrap()
            .get("code")
            .and_then(Tree::as_str),
        Some("FROB-REF-724")
    );
    let help = checked(&call(&["session", "open", "--help", "--json"]), 0);
    assert!(
        help.get("result")
            .unwrap()
            .get("input_schema")
            .unwrap()
            .get("properties")
            .unwrap()
            .get("idempotency_key")
            .is_some()
    );
}

#[cfg(feature = "referee")]
#[test]
fn sim_run_then_sim_replay_verifies_bitwise_via_cli() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let store = std::env::temp_dir().join(format!(
        "frob_cli_sim_replay_{}_{nanos}.db",
        std::process::id()
    ));
    let call_store = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_frob"))
            .env_remove("FROB_DISPATCH")
            .env_remove("FROB_SESSION")
            .env("FROB_STORE", &store)
            .args(args)
            .output()
            .expect("run built frob CLI")
    };

    // 1. Run a short referee G1 rollout (12 steps at 480 Hz -> 1 chunk)
    let sim_out = call_store(&[
        "sim",
        "run",
        "g1",
        "--tier",
        "referee",
        "--seconds",
        "0.025",
        "--key",
        "cli-sr-1",
        "--json",
    ]);
    let sim_code = sim_out.status.code().expect("exit code");
    assert!(sim_code == 0 || sim_code == 2, "{sim_out:?}");
    let sim_env = checked(&sim_out, u8::try_from(sim_code).unwrap());
    let run_id = sim_env
        .get("result")
        .unwrap()
        .get("run")
        .and_then(Tree::as_str)
        .unwrap();

    // 2. Replay by --run + --world -> exit 0, Bitwise
    let rp_env = checked(
        &call_store(&[
            "sim", "replay", "--run", run_id, "--world", "0", "--key", "cli-rp-1", "--json",
        ]),
        0,
    );
    let rp_res = rp_env.get("result").unwrap();
    assert_eq!(rp_res.get("class").and_then(Tree::as_str), Some("D2"));
    assert_eq!(rp_res.get("from").and_then(Tree::as_int53), Some(0));
    assert_eq!(rp_res.get("to").and_then(Tree::as_int53), Some(12));
    assert_eq!(
        rp_res.get("compared_points").and_then(Tree::as_int53),
        Some(1)
    );
    assert_eq!(rp_res.get("result").and_then(Tree::as_str), Some("Bitwise"));

    // 3. Replay by positional episode id -> exit 0, Bitwise
    let ep_arg = format!("{run_id}/0/0");
    let rp_ep = checked(
        &call_store(&["sim", "replay", &ep_arg, "--key", "cli-rp-2", "--json"]),
        0,
    );
    assert_eq!(
        rp_ep
            .get("result")
            .unwrap()
            .get("result")
            .and_then(Tree::as_str),
        Some("Bitwise")
    );

    // 4. Unknown run id refuses FROB-REF-802 (exit 3)
    let missing = checked(
        &call_store(&[
            "sim", "replay", "--run", "r:19e2", "--world", "0", "--key", "cli-rp-3", "--json",
        ]),
        3,
    );
    assert_eq!(
        missing
            .get("refusal")
            .unwrap()
            .get("code")
            .and_then(Tree::as_str),
        Some("FROB-REF-802")
    );
}

#[test]
fn wired_session_sim_estimate_and_eval_rank_agreement_work_live_via_cli() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let state_file = std::env::temp_dir().join(format!(
        "frob_cli_session_state_{}_{nanos}.json",
        std::process::id()
    ));
    // A referee build records each eval run; without a store path that lands in the crate folder.
    let store = state_file.with_extension("db");
    let call_with_state = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_frob"))
            .env_remove("FROB_DISPATCH")
            .env_remove("FROB_SESSION")
            .env("FROB_SESSION_STATE", &state_file)
            .env("FROB_STORE", &store)
            .args(args)
            .output()
            .expect("run built frob CLI")
    };

    // 1. Live session lifecycle across separate CLI processes persisted via FROB_SESSION_STATE
    let open = checked(
        &call_with_state(&[
            "session",
            "open",
            "--scopes",
            "design:write,sim:run",
            "--budget",
            "gpu_s=600,cpu_core_s=7200",
            "--namespace",
            "cli-e2e",
            "--key",
            "cli-s-1",
            "--json",
        ]),
        0,
    );
    let sid = open
        .get("result")
        .and_then(|r| r.get("session"))
        .and_then(Tree::as_str)
        .expect("session id")
        .to_owned();
    assert!(sid.starts_with("s:"));

    let focus = checked(
        &call_with_state(&["session", "focus", "mission", "--json"]),
        0,
    );
    assert_eq!(
        focus
            .get("result")
            .and_then(|r| r.get("focus"))
            .and_then(Tree::as_str),
        Some("mission")
    );

    let show = checked(&call_with_state(&["session", "show", "--json"]), 0);
    let show_res = show.get("result").expect("show result");
    assert_eq!(
        show_res.get("namespace").and_then(Tree::as_str),
        Some("cli-e2e")
    );
    assert_eq!(
        show_res.get("focus").and_then(Tree::as_str),
        Some("mission")
    );

    let close = checked(
        &call_with_state(&["session", "close", "--key", "cli-sc-1", "--json"]),
        0,
    );
    assert_eq!(
        close
            .get("result")
            .and_then(|r| r.get("released"))
            .and_then(Tree::as_array)
            .unwrap(),
        &[Tree::Str(sid)]
    );

    // 2. Live sim.estimate on the exact registry example
    let est = checked(
        &call(&[
            "sim",
            "estimate",
            "quad-a",
            "--scene",
            "terrain:stairs@0.4",
            "--worlds",
            "2048",
            "--seconds",
            "20",
            "--tier",
            "gpu-cuda",
            "--json",
        ]),
        0,
    );
    assert_eq!(
        est.get("result")
            .and_then(|r| r.get("memory"))
            .and_then(|m| m.get("fits")),
        Some(&Tree::Bool(true))
    );

    // 3. Live eval.rank-agreement wired to frob-opt::selecting_rung
    let ra_k2 = checked(
        &call_with_state(&[
            "eval",
            "rank-agreement",
            "--fixture",
            "forty-design-winner-third",
            "--k",
            "2",
            "--m",
            "1",
            "--band",
            "true-top-10",
            "--key",
            "cli-ra-k2",
            "--json",
        ]),
        2,
    );
    let row_k2 = &ra_k2
        .get("result")
        .and_then(|r| r.get("strata"))
        .and_then(Tree::as_array)
        .unwrap()[0];
    assert_eq!(
        row_k2.get("mode").and_then(Tree::as_str),
        Some("discard-only")
    );
    assert_eq!(
        row_k2.get("mode_reason").and_then(Tree::as_str),
        Some("winner-lost")
    );

    let ra_k3 = checked(
        &call_with_state(&[
            "eval",
            "rank-agreement",
            "--fixture",
            "forty-design-winner-third",
            "--k",
            "3",
            "--m",
            "1",
            "--key",
            "cli-ra-k3",
            "--json",
        ]),
        0,
    );
    let row_k3 = &ra_k3
        .get("result")
        .and_then(|r| r.get("strata"))
        .and_then(Tree::as_array)
        .unwrap()[0];
    assert_eq!(row_k3.get("mode").and_then(Tree::as_str), Some("selective"));
    assert_eq!(row_k3.get("admissible"), Some(&Tree::Bool(true)));
}

#[test]
fn docking_cli_rejects_a_midpoint_certificate_for_an_open_interval() {
    use frob_core::id::hash_blob;
    use std::fs;

    fn string<'a>(node: &'a Tree, field: &str) -> &'a str {
        node.get(field).and_then(Tree::as_str).expect(field)
    }

    fn alias(result: &Tree) -> &Tree {
        result
            .get("certificates")
            .and_then(Tree::as_array)
            .unwrap()
            .iter()
            .find(|c| string(c, "kind") == "alias-pair")
            .expect("independently audited exclusion")
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("dock-cli-{}-{stamp}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mission = |args: &[&str], exit| {
        let output = Command::new(env!("CARGO_BIN_EXE_frob"))
            .env_clear()
            .env("FROB_STORE", root.join("ledger.db"))
            .arg("mission")
            .args(args)
            .args(["--json", "--no-daemon"])
            .output()
            .expect("run mission CLI");
        let env = checked(&output, exit);
        env.get(if exit == 0 { "result" } else { "refusal" })
            .unwrap()
            .clone()
    };
    let synthesize = |key: &str, exit| {
        let input = root.join(format!("{key}.fmission"));
        let store = root.join(key);
        mission(
            &[
                "synthesize",
                input.to_str().unwrap(),
                "--out-dir",
                store.to_str().unwrap(),
                "--key",
                key,
            ],
            exit,
        )
    };
    for (key, bound) in [("range", "1/2..3/4"), ("midpoint", "7/12")] {
        let input = root.join(format!("{key}.fmission"));
        mission(
            &[
                "new",
                "--template",
                "docking",
                "--set",
                "gains=3/4,1",
                "--set",
                &format!("command_bound={bound}"),
                "--set",
                "reading_error=0",
                "--out",
                input.to_str().unwrap(),
            ],
            0,
        );
    }

    let range = synthesize("range", 0);
    let point = synthesize("midpoint", 0);
    let answer = string(&range, "answer_path");
    let target = alias(&range);
    let donor = alias(&point);
    let proof = target.get("recomputed").unwrap();
    assert_eq!(string(proof, "domain_lo"), "1/2");
    assert_eq!(string(proof, "domain_hi"), "2/3");
    assert_eq!(
        proof.get("domain_closed").and_then(Tree::as_array).unwrap(),
        &[Tree::Bool(true), Tree::Bool(false)]
    );
    let point_proof = donor.get("recomputed").unwrap();
    assert!(point_proof.get("domain_parameter").is_none());
    assert_eq!(string(point_proof, "worst_case_position_error_lb"), "1/8");
    let cells = mission(&["separate", answer], 0);
    let blocked = &cells.get("blocked_cells").unwrap().as_array().unwrap()[0];
    assert_eq!(string(blocked, "worst_case_position_error_lb_m"), "1/8");
    assert_eq!(string(blocked, "cell_worst_case_position_error_lb_m"), "0");
    let winning = &cells.get("separable_cells").unwrap().as_array().unwrap()[0];
    assert_eq!(string(winning, "uniform_separation_margin_inf"), "1/6");
    let probes = winning
        .get("uniform_winning_probe_intervals")
        .and_then(Tree::as_array)
        .unwrap();
    assert_eq!(probes.len(), 1);
    assert_eq!(string(&probes[0], "bracket"), "[2/3, 2/3]");
    for verb in ["show", "refute"] {
        mission(&[verb, answer], 0);
    }
    assert_eq!(
        synthesize("range", 0).get("replayed_idempotent"),
        Some(&Tree::Bool(true))
    );

    // Keep the range cell's identity and paths. Substitute the real proof for its
    // midpoint, including the audited fields, and bind the receipt to the new bytes.
    for path in ["bundle_path", "query_path"] {
        fs::copy(string(donor, path), string(target, path)).unwrap();
    }
    let mut fields = target.as_object().unwrap().to_vec();
    for key in ["bundle_digest", "query_digest", "merkle_root", "recomputed"] {
        let (_, value) = fields.iter_mut().find(|(k, _)| k == key).unwrap();
        *value = donor.get(key).unwrap().clone();
    }
    let before = fs::read_to_string(answer).unwrap();
    let old = target.to_canonical().unwrap();
    let new = Tree::Obj(fields).to_canonical().unwrap();
    assert_eq!(before.matches(old.as_str()).count(), 1);
    let after = before.replacen(old.as_str(), new.as_str(), 1);
    let mut keys = fs::read_dir(root.join("range/keys")).unwrap();
    let receipt = keys.next().unwrap().unwrap().path();
    assert!(keys.next().is_none());
    let raw = fs::read_to_string(&receipt).unwrap();
    let digest = hash_blob(before.as_bytes()).to_hex();
    assert_eq!(raw.matches(digest.as_str()).count(), 1);
    let sealed = raw.replacen(&digest, &hash_blob(after.as_bytes()).to_hex(), 1);
    assert_ne!(raw, sealed);
    fs::write(answer, &after).unwrap();
    fs::write(&receipt, &sealed).unwrap();
    for verb in ["show", "separate", "refute"] {
        let refusal = mission(&[verb, answer], 3);
        assert_eq!(string(&refusal, "code"), "FROB-REF-802");
        assert_eq!(
            string(&refusal, "observed"),
            "inconsistent stored mission answer"
        );
    }
    let refusal = synthesize("range", 3);
    assert_eq!(string(&refusal, "code"), "FROB-REF-819");
    assert_eq!(
        string(&refusal, "observed"),
        "audited proof does not cover the recorded mission cell"
    );
    assert_eq!(fs::read_to_string(answer).unwrap(), after);
    assert_eq!(fs::read_to_string(receipt).unwrap(), sealed);
}

#[test]
fn rank_agreement_requires_the_last_requested_finalist() {
    // A referee build records each eval run; without a store path that lands in the crate folder.
    let store = std::env::temp_dir().join(format!(
        "frob-cli-finalist-{}-{}.db",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let call_with_store = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_frob"))
            .env_remove("FROB_DISPATCH")
            .env_remove("FROB_SESSION")
            .env("FROB_STORE", &store)
            .args(args)
            .output()
            .expect("run the built CLI")
    };
    // The winner stays first, but the fixture exchanges ranks 21 and 22.
    for (k, key, exit, recall) in [
        ("21", "cli-ra-m21-k21", 2, 0.952381),
        ("22", "cli-ra-m21-k22", 0, 1.0),
    ] {
        let env = checked(
            &call_with_store(&[
                "eval",
                "rank-agreement",
                "--fixture",
                "forty-design-selective",
                "--k",
                k,
                "--m",
                "21",
                "--band",
                "true-top-10",
                "--key",
                key,
                "--json",
            ]),
            exit,
        );
        let result = env.get("result").unwrap();
        assert_eq!(result.get("synthetic"), Some(&Tree::Bool(true)));
        let row = &result.get("strata").and_then(Tree::as_array).unwrap()[0];
        assert_eq!(
            row.get("containment_rank").and_then(Tree::as_int53),
            Some(22)
        );
        assert_eq!(row.get("top_k_recall").and_then(Tree::as_f64), Some(recall));
        assert_eq!(row.get("admissible"), Some(&Tree::Bool(exit == 0)));
        assert_eq!(row.get("regret").and_then(Tree::as_f64), Some(0.0));
    }
}

#[test]
fn schema_declared_examples_validate() {
    for (id, _) in &frob_verbs::registry::SCHEMAS {
        let output = call(&["schema", id.as_str(), "--json"]);
        assert!(
            output.status.success(),
            "schema {}: {output:?}",
            id.as_str()
        );
        let envelope = checked(&output, 0);
        let result = envelope.get("result").unwrap();
        let schema = Schema::compile(result.get("schema").unwrap().clone()).unwrap();
        schema
            .validate(result.get("example").unwrap())
            .unwrap_or_else(|error| panic!("schema {}: {error:?}", id.as_str()));
    }
}

#[test]
fn refusal_802_schema_unknown_name_lists_nearest() {
    let unknown = checked(&call(&["schema", "doctr", "--json"]), 3);
    let refusal = unknown.get("refusal").unwrap();
    assert_eq!(refusal.get("pointer").and_then(Tree::as_str), Some("/id"));
    assert!(
        refusal
            .get("observed")
            .and_then(Tree::as_str)
            .unwrap()
            .split(", ")
            .any(|name| name == "doctor")
    );
}

#[test]
fn refusal_720_named_action_checks_its_own_scope() {
    // Synthetic registry data. Dispatch validation and authorization are the real pipeline.
    let mut entry = *SYNTHETIC_VERBS
        .iter()
        .find(|entry| entry.name == "design.check")
        .unwrap();
    entry.actions = &[Action {
        name: "maintain",
        kind: Kind::Admin,
        capabilities: &[Scope("design:admin")],
        paginated: false,
        destructive: true,
    }];
    let refusals = embedded_registry().unwrap();
    let raw = r#"{"$id":"frob.design.check.in/1","type":"object","properties":{},"additionalProperties":false}"#;
    let derived = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(&entry, &derived, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![entry],
        [(entry.name.into(), schema)].into(),
        refusals.clone(),
    );
    let request = Request::new(
        entry.name,
        Tree::parse(br#"{"action":"maintain"}"#).unwrap(),
    )
    .with_auth(SessionAuth::scoped("reader", ["design:read"]));
    let denied = pipeline.prepare(&request).unwrap().unwrap_err();
    assert_eq!(denied.refusal_code(), Some("FROB-REF-720"));
    let allowed = request.with_auth(SessionAuth::scoped("maintainer", ["design:admin"]));
    let resolved = pipeline.prepare(&allowed).unwrap().unwrap();
    assert_eq!(resolved.kind, Kind::Admin);
}

#[test]
fn grammar_from_schema() {
    // Synthetic registry entry, with an independently declared positional.
    let argv = ["design", "check", "quad-a"].map(str::to_owned);
    let (entry, count) = grammar::locate(SYNTHETIC_VERBS, &argv).unwrap();
    let shape = Tree::parse(br#"{"type":"object","x-frob-cli":{"positional":["design"]},"properties":{"design":{"type":"string"}}}"#).unwrap();
    assert_eq!(
        grammar::parse(entry, &shape, &argv[count..]).unwrap(),
        Tree::parse(br#"{"design":"quad-a"}"#).unwrap()
    );

    // Exercise the real derivation of two common flags on a synthetic run entry.
    let run = SYNTHETIC_VERBS
        .iter()
        .find(|entry| entry.kind == Kind::Run)
        .unwrap();
    let flags = [
        "--estimate",
        "--key",
        "run-1",
        "--envelope-scope",
        "gate:example",
    ]
    .map(str::to_owned);
    let args = grammar::parse(run, &Tree::Obj(vec![]), &flags).unwrap();
    assert_eq!(
        args.get("estimate_only").and_then(Tree::as_bool),
        Some(true)
    );
    assert_eq!(
        args.get("idempotency_key").and_then(Tree::as_str),
        Some("run-1")
    );
    assert_eq!(
        args.get("envelope_scope").and_then(Tree::as_str),
        Some("gate:example")
    );
    assert!(grammar::parse(run, &Tree::Obj(vec![]), &["--evict".into()]).is_err());
}

struct SyntheticSection(&'static str);

impl DoctorSection for SyntheticSection {
    fn name(&self) -> &'static str {
        "zz-test"
    }

    fn run(&self, cx: &DispatchCx) -> Result<SectionReport, HandlerFault> {
        cx.checkpoint()
            .map_err(|error| HandlerFault::Unmapped(error.to_string()))?;
        let finding = Tree::Obj(vec![
            ("code".into(), Tree::Str("synthetic-section".into())),
            ("severity".into(), Tree::Str(self.0.into())),
        ]);
        Ok(SectionReport {
            findings: vec![finding],
            ..SectionReport::default()
        })
    }
}

#[test]
fn doctor_section_registration_and_severity() {
    let entry = lookup("doctor").unwrap();
    let raw = frob_verbs::registry::lookup_schema(entry.input_schema.as_str()).unwrap();
    let registry = embedded_registry().unwrap();
    let schema = InputSchema::compile_for(entry, raw, registry).unwrap();
    let cases: [(&'static [&'static dyn DoctorSection], u8); 2] = [
        (&[&SyntheticSection("high")], 2),
        (&[&SyntheticSection("info")], 0),
    ];
    for (extra, expected_exit) in cases {
        let mut table = frob_verbs::handlers::handler_table();
        frob_verbs::operator::doctor::register(&mut table, extra);
        let pipeline = Pipeline::new(
            vec![*entry],
            [(entry.name.into(), schema.clone())].into(),
            registry.clone(),
        );
        let dispatch = InProcess::new(pipeline, table);
        let req = Request::new(entry.name, Tree::Obj(vec![]));
        let (_, answer) = dispatch
            .submit(&DispatchCx::new(), &req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(answer.exit().code(), expected_exit);
        let report = answer.tree().get("result").unwrap().as_object().unwrap();
        assert_eq!(
            report
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            [
                "envelope_class",
                "linked_verbs_ratio",
                "mujoco_oracle",
                "sibling_canary",
                "stack_lock",
                "stack_receipt",
                "zz-test",
            ]
        );
    }
}

#[test]
fn operator_socket_parity() {
    let verbs = ["doctor", "capabilities"].map(|name| *lookup(name).unwrap());
    let refusals = embedded_registry().unwrap();
    let schemas = verbs
        .iter()
        .map(|entry| {
            let raw = frob_verbs::registry::lookup_schema(entry.input_schema.as_str()).unwrap();
            let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
            (
                entry.name.to_owned(),
                InputSchema::compile_for(entry, &merged, refusals).unwrap(),
            )
        })
        .collect();
    let backend = InProcess::new(
        Pipeline::new(verbs.to_vec(), schemas, refusals.clone()),
        frob_verbs::handlers::handler_table(),
    );
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = format!("/tmp/frob-bd022-{}-{nanos}.sock", std::process::id());
    let server =
        RpcServerHandle::spawn_current_uid(&path, Arc::new(backend), refusals.clone()).unwrap();
    for entry in verbs {
        let remote = Command::new(env!("CARGO_BIN_EXE_frob"))
            .env("FROB_DISPATCH", "socket")
            .env("FROB_SOCKET", &path)
            .env_remove("FROB_SESSION")
            .args([entry.name, "--json"])
            .output()
            .unwrap();
        checked(&remote, 0);
        assert_eq!(remote.stdout, call(&[entry.name, "--json"]).stdout);
    }
    assert_eq!(server.shutdown().unwrap().completed, 2);
}

#[test]
fn process_options_registries_root_and_session_token_file() {
    use std::fs;
    use std::path::Path;

    let repo_registries = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("registries");
    let reg_str = repo_registries.to_str().unwrap();

    // Valid --registries-root (separate and `=` forms) + --no-daemon + --session=<val>.
    checked(
        &call(&[
            "--registries-root",
            reg_str,
            "--no-daemon",
            "--session=tok_eq_test",
            "doctor",
            "--section",
            "stack_receipt",
            "--json",
        ]),
        0,
    );
    let eq_arg = format!("--registries-root={reg_str}");
    checked(
        &call(&[&eq_arg, "doctor", "--section", "stack_receipt", "--json"]),
        0,
    );

    // Invalid --registries-root fails closed with FROB-REF-802 at /registries_root.
    let bad_root = checked(
        &call(&[
            "--registries-root",
            "/nonexistent/frob/registries/dir",
            "doctor",
            "--json",
        ]),
        3,
    );
    let ref_root = bad_root.get("refusal").unwrap();
    assert_eq!(
        ref_root.get("code").and_then(Tree::as_str),
        Some("FROB-REF-802")
    );
    assert_eq!(
        ref_root.get("pointer").and_then(Tree::as_str),
        Some("/registries_root")
    );

    // Valid --session-token-file succeeds; empty or missing token file fails with FROB-REF-802.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let valid_tok =
        std::env::temp_dir().join(format!("frob-cli-tok-{}-{nanos}.txt", std::process::id()));
    let empty_tok = std::env::temp_dir().join(format!(
        "frob-cli-empty-tok-{}-{nanos}.txt",
        std::process::id()
    ));
    fs::write(&valid_tok, "tok_from_file_1234\n").unwrap();
    fs::write(&empty_tok, "   \n").unwrap();

    checked(
        &call(&[
            "--session-token-file",
            valid_tok.to_str().unwrap(),
            "--no-daemon",
            "doctor",
            "--section",
            "stack_receipt",
            "--json",
        ]),
        0,
    );

    for (flag_args, expected_ptr) in [
        (
            vec![
                "--session-token-file",
                empty_tok.to_str().unwrap(),
                "doctor",
                "--json",
            ],
            "/session_token_file",
        ),
        (
            vec![
                "--session-token-file",
                "/nonexistent/frob/session.token",
                "doctor",
                "--json",
            ],
            "/session_token_file",
        ),
        (vec!["doctor", "--json", "--session"], "/session"),
        (
            vec!["doctor", "--json", "--registries-root"],
            "/registries_root",
        ),
        (
            vec!["doctor", "--json", "--session-token-file"],
            "/session_token_file",
        ),
    ] {
        let env = checked(&call(&flag_args), 3);
        let refusal = env.get("refusal").unwrap();
        assert_eq!(
            refusal.get("code").and_then(Tree::as_str),
            Some("FROB-REF-802"),
            "args={flag_args:?}"
        );
        assert_eq!(
            refusal.get("pointer").and_then(Tree::as_str),
            Some(expected_ptr),
            "args={flag_args:?}"
        );
    }
}

#[test]
fn a_preanalysis_is_a_table_for_people_and_a_record_for_programs() {
    let rule = "paired-clopper-pearson/1";
    let ask = ["eval", "preanalyze", "--rule", rule, "--n", "64"];
    let answer = checked(&call(&[&ask[..], &["--json"]].concat()), 0);
    let record = answer.get("result").unwrap();
    let hash = record.get("hash").and_then(Tree::as_str).unwrap();

    let out = call(&ask);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let table = String::from_utf8(out.stdout).unwrap();
    let head = format!("{rule} at n = 64, margin 0.05, \u{3b1} = 0.05: 2145 outcomes\n");
    assert!(table.starts_with(&head), "{table}");
    assert!(table.contains("first reachable at n = 86"), "{table}");
    assert!(table.ends_with(&format!("\nRecord {hash}\n")), "{table}");
}

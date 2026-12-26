//! `VERBS-weights` registry and M0 live-handler tests (`WP-82`, `GATE-TETHER-02`, `GATE-WSP-01`).

use std::collections::{BTreeMap, BTreeSet};

use frob_verbs::envelope::{Schema, Tree, embedded_registry};
use frob_verbs::registry::{
    Kind, MAX_TOOLS_PER_TASK_CLUSTER, Milestone, Tier, VERBS, VerbEntry, lookup_schema, lookup_tool,
};

#[cfg(feature = "handlers")]
fn scratch_meter_store() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir()
        .join(format!(
            "frob-cluster-weights-meter-{}-{nanos}-{seq}",
            std::process::id()
        ))
        .join("ledger.db")
}

fn weights_rows() -> impl Iterator<Item = &'static VerbEntry> {
    VERBS.iter().filter(|entry| entry.cluster == "weights")
}

#[test]
fn rows_present_exact_nine() {
    let expected = [
        (
            "weights.bisect",
            Kind::Run,
            Milestone::M0,
            Tier::F,
            "weights:run",
        ),
        (
            "weights.compose",
            Kind::Mutate,
            Milestone::M0,
            Tier::F,
            "weights:write",
        ),
        (
            "weights.diff",
            Kind::Read,
            Milestone::M0,
            Tier::S,
            "weights:read",
        ),
        (
            "weights.dormant",
            Kind::Run,
            Milestone::M0,
            Tier::F,
            "weights:run",
        ),
        (
            "weights.eval",
            Kind::Run,
            Milestone::M1,
            Tier::F,
            "weights:run",
        ),
        (
            "weights.inspect",
            Kind::Read,
            Milestone::M0,
            Tier::S,
            "weights:read",
        ),
        (
            "weights.patch",
            Kind::Mutate,
            Milestone::M0,
            Tier::F,
            "weights:write",
        ),
        (
            "weights.promote",
            Kind::Mutate,
            Milestone::M1,
            Tier::F,
            "weights:write",
        ),
        (
            "weights.xray",
            Kind::Run,
            Milestone::M0,
            Tier::F,
            "weights:run",
        ),
    ];
    let rows: Vec<_> = weights_rows().collect();
    assert_eq!(rows.len(), 9, "cluster weights must have exactly 9 rows");
    for (row, (name, kind, milestone, tier, scope)) in rows.into_iter().zip(expected) {
        assert_eq!(
            (row.name, row.kind, row.first_milestone, row.tier),
            (name, kind, milestone, tier)
        );
        assert_eq!(
            row.capabilities
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>(),
            [scope]
        );
        assert_eq!(row.owner, "frob-weights");
        assert_eq!(row.idempotent, kind == Kind::Read);
        assert_eq!(lookup_tool(&row.tool_name()).map(|e| e.name), Some(name));
        if kind == Kind::Run {
            assert_eq!(row.wait.map(|w| w.cli), Some("to-completion"));
            assert!(
                row.examples
                    .iter()
                    .all(|ex| ex.split_whitespace().any(|t| t == "--key"))
            );
        }
    }
}

fn expected_weights_chapter_codes(verb: &str) -> &'static [u16] {
    match verb {
        "weights.inspect" | "weights.diff" | "weights.xray" => &[503, 816, 832],
        "weights.dormant" => &[503, 507, 816, 832],
        "weights.patch" => &[503, 504, 505, 507, 508, 509, 510, 816, 832],
        "weights.compose" => &[503, 504, 505, 506, 816, 832],
        "weights.bisect" => &[503, 506, 816, 832],
        "weights.eval" => &[503, 505, 816, 832],
        "weights.promote" => &[503, 505, 506, 816, 832],
        other => panic!("unexpected weights verb `{other}`"),
    }
}

fn expected_weights_all_codes(verb: &str, kind: Kind) -> BTreeSet<u16> {
    let mut expected: BTreeSet<u16> = expected_weights_chapter_codes(verb)
        .iter()
        .copied()
        .collect();
    let kind_codes: &[u16] = match kind {
        Kind::Read => &[720, 723, 724, 802],
        Kind::Run => &[701, 702, 703, 704, 720, 723, 724, 761, 802, 803, 805, 808],
        Kind::Mutate => &[720, 723, 724, 725, 802, 803, 804, 805],
        Kind::Admin => &[720, 723, 724, 802],
    };
    expected.extend(kind_codes);
    expected
}

fn verify_weights_row_refusals(
    verb: &str,
    kind: Kind,
    chapter_codes: &BTreeSet<u16>,
    derived_codes: &BTreeSet<u16>,
) -> Result<(), String> {
    let want_chapter: BTreeSet<u16> = expected_weights_chapter_codes(verb)
        .iter()
        .copied()
        .collect();
    if chapter_codes != &want_chapter {
        return Err(format!(
            "{verb}: chapter refusals {chapter_codes:?} != expected {want_chapter:?}"
        ));
    }
    let want_all = expected_weights_all_codes(verb, kind);
    if derived_codes != &want_all {
        return Err(format!(
            "{verb}: derived all_refusals {derived_codes:?} != expected {want_all:?}"
        ));
    }
    if derived_codes.contains(&443) {
        return Err(format!(
            "{verb}: must never list sensor refusal FROB-REF-443"
        ));
    }
    Ok(())
}

#[test]
fn refusal_lists_match_nwsp_ref_and_kind_rules() {
    let registry = embedded_registry().unwrap();
    let mut rows_checked = 0usize;
    for row in weights_rows() {
        rows_checked += 1;
        for (kind, id) in [("in", row.input_schema), ("out", row.output_schema)] {
            assert_eq!(id.as_str(), format!("frob.{}.{kind}/1", row.name));
            let doc = Tree::parse(lookup_schema(id.as_str()).unwrap().as_bytes()).unwrap();
            let example = &doc.get("examples").and_then(Tree::as_array).unwrap()[0];
            Schema::compile(doc.clone())
                .unwrap()
                .validate(example)
                .unwrap();
        }
        let raw = lookup_schema(row.input_schema.as_str()).unwrap();
        let codes = row.all_refusals_with(raw, registry);
        assert!(
            codes
                .iter()
                .all(|c| c.typed().and_then(|code| registry.row(code)).is_some()),
            "{} lists a refusal absent from registries/refusals.toml",
            row.name
        );

        let chapter_set: BTreeSet<u16> = row.refusals.iter().map(|c| c.number()).collect();
        let derived_set: BTreeSet<u16> = codes.iter().map(|c| c.code).collect();
        verify_weights_row_refusals(row.name, row.kind, &chapter_set, &derived_set)
            .unwrap_or_else(|err| panic!("{err}"));

        // Isolated negative plant 1 (CopperOriole review): dropping FROB-REF-832 must fail.
        let mut drop_832_chapter = chapter_set.clone();
        let mut drop_832_derived = derived_set.clone();
        drop_832_chapter.remove(&832);
        drop_832_derived.remove(&832);
        assert!(
            verify_weights_row_refusals(row.name, row.kind, &drop_832_chapter, &drop_832_derived)
                .is_err(),
            "{}: isolated plant dropping FROB-REF-832 must fail",
            row.name
        );
    }
    assert_eq!(rows_checked, 9);

    // Isolated negative plant 2 (CopperOriole review): dropping a verb-specific code must fail.
    for (verb, drop_code) in [("weights.dormant", 507u16), ("weights.patch", 509u16)] {
        let row = weights_rows()
            .find(|r| r.name == verb)
            .expect("weights row present");
        let raw = lookup_schema(row.input_schema.as_str()).unwrap();
        let mut chapter_set: BTreeSet<u16> = row.refusals.iter().map(|c| c.number()).collect();
        let mut derived_set: BTreeSet<u16> = row
            .all_refusals_with(raw, registry)
            .into_iter()
            .map(|c| c.code)
            .collect();
        chapter_set.remove(&drop_code);
        derived_set.remove(&drop_code);
        assert!(
            verify_weights_row_refusals(row.name, row.kind, &chapter_set, &derived_set).is_err(),
            "{verb}: isolated plant dropping verb-specific code {drop_code} must fail"
        );
    }
}

#[test]
fn examples_parse_against_generated_cli() {
    use frob_verbs::registry::parse_arguments;

    for row in weights_rows() {
        let raw = lookup_schema(row.input_schema.as_str()).unwrap();
        let schema_doc = Tree::parse(raw.as_bytes()).unwrap();
        let common = row.common_properties();
        assert!(
            !row.examples.is_empty(),
            "{} must have at least one example",
            row.name
        );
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
                .unwrap_or_else(|e| {
                    panic!("{} example `{example}` failed CLI parse: {e:?}", row.name)
                });
            assert!(parsed.as_object().is_some());
        }
    }
}

#[test]
fn mcp_names_one_to_one_and_task_clusters_bounded() {
    let mut tools = BTreeSet::new();
    let mut tc_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in weights_rows() {
        let tool = row.tool_name();
        assert!(tool.starts_with("weights_"), "unexpected tool name {tool}");
        assert!(tools.insert(tool));
        for &tc in row.task_clusters {
            *tc_counts.entry(tc).or_insert(0) += 1;
        }
    }
    assert_eq!(tools.len(), 9);
    for (tc, count) in tc_counts {
        assert!(
            count <= MAX_TOOLS_PER_TASK_CLUSTER,
            "task cluster `{tc}` has {count} > {MAX_TOOLS_PER_TASK_CLUSTER} tools"
        );
    }
}

#[test]
fn run_rows_have_six_common_properties_and_wait_bounds() {
    for row in weights_rows().filter(|r| r.kind == Kind::Run) {
        let raw = lookup_schema(row.input_schema.as_str()).unwrap();
        let derived = row.input_schema_with_common_fields_json(raw).unwrap();
        let doc = Tree::parse(derived.as_bytes()).unwrap();
        let props = doc.get("properties").unwrap();
        for flag in [
            "sync_wait_ms",
            "idempotency_key",
            "budget",
            "estimate_only",
            "on_cancel",
            "envelope_scope",
        ] {
            assert!(props.get(flag).is_some(), "{} missing {flag}", row.name);
        }
        let schema = Schema::compile(doc).unwrap();
        // sync_wait_ms > 30000 rejected by schema.
        let mut bad = Tree::parse(raw.as_bytes())
            .unwrap()
            .get("examples")
            .and_then(Tree::as_array)
            .unwrap()[0]
            .clone();
        if let Tree::Obj(ref mut members) = bad {
            members.push(("sync_wait_ms".into(), Tree::Num("30001".into())));
        }
        assert!(schema.validate(&bad).is_err());
    }
}

#[cfg(feature = "handlers")]
fn bank_test_dir(name: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let started_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "frob_{name}_{}_{started_ns}_{seq}",
        std::process::id()
    ));
    std::fs::create_dir(&dir).unwrap();
    dir
}

#[cfg(feature = "handlers")]
#[test]
fn weights_patch_pins_measured_bank_before_writing() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};

    let tmp = bank_test_dir("patch_anchors");
    let stack = tmp.join("stack.json");
    let input = tmp.join("base.safetensors");
    let output = tmp.join("out.safetensors");
    let bank = tmp.join("anchors.json");
    let spec = tmp.join("spec.json");
    let base = SafeTensorsArchive {
        tensors: [(
            "w".to_owned(),
            TensorData::from_f64(vec![1, 1], &[0.0], TensorDtype::F64).unwrap(),
        )]
        .into(),
        metadata: BTreeMap::new(),
    };
    fs::write(&input, base.encode_canonical().unwrap()).unwrap();
    let registry = embedded_registry().unwrap();
    let schemas = ["weights.patch", "weights.compose", "weights.bisect"]
        .into_iter()
        .map(|name| {
            let entry = lookup(name).unwrap();
            let schema = lookup_schema(entry.input_schema.as_str()).unwrap();
            let merged = entry.input_schema_with_common_fields_json(schema).unwrap();
            (
                name.to_owned(),
                InputSchema::compile_for(entry, &merged, registry).unwrap(),
            )
        })
        .collect();
    let runner = InProcess::new(
        Pipeline::new(VERBS.to_vec(), schemas, registry.clone()),
        handler_table(),
    )
    .with_store_path(scratch_meter_store());
    let cx = DispatchCx::new();
    let submit = |verb: &str, key: &str, supplied: bool| {
        let (parameter, file) = match verb {
            "weights.compose" => ("patches", &spec),
            "weights.bisect" => ("stack", &stack),
            _ => ("spec", &spec),
        };
        let mut args = vec![
            (
                "weight".into(),
                Tree::Str(input.to_string_lossy().into_owned()),
            ),
            (
                parameter.into(),
                Tree::Str(file.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str(key.to_owned())),
        ];
        if verb != "weights.bisect" {
            args.push((
                "out".into(),
                Tree::Str(output.to_string_lossy().into_owned()),
            ));
        }
        if supplied {
            args.push((
                "anchor_bank".into(),
                Tree::Str(bank.to_string_lossy().into_owned()),
            ));
        }
        let req = Request::new(verb, Tree::Obj(args));
        let mut stream = runner.submit(&cx, &req).unwrap();
        match stream.next_frame(&cx).unwrap().unwrap() {
            Frame::Envelope(env) => env,
            Frame::Progress(_) => panic!("unexpected progress frame"),
        }
    };
    let run = |key: &str, supplied| submit("weights.patch", key, supplied);
    let edit = |pin: &str| {
        format!(
            r#"{{"operator":"RankKCausalEdit","tensor":"w","u":[[1]],"v":[[1]],"sigma":[0.001953125],"tikhonov_lambda":32.5,"max_anchor_leakage":0.0078125{pin}}}"#
        )
    };
    fs::write(&spec, edit("")).unwrap();
    fs::write(&bank, r#"{"samples":[[1],[8]]}"#).unwrap();
    let first = run("first-bank", true);
    assert_eq!(first.exit().code(), 0, "{}", first.as_str());
    let result = first.tree().get("result").unwrap();
    let out_schema = Schema::compile(
        Tree::parse(
            lookup_schema("frob.weights.patch.out/1")
                .unwrap()
                .as_bytes(),
        )
        .unwrap(),
    )
    .unwrap();
    out_schema.validate(result).unwrap();
    let id = result
        .get("anchor_bank_digest")
        .and_then(Tree::as_str)
        .unwrap();
    assert_eq!(
        id,
        "91785cb0c65ebc0556d617807177938d7d917352e468152c7fbda5fa36918c16"
    );
    let bytes = fs::read(&output).unwrap();
    let written = SafeTensorsArchive::decode_and_verify(&bytes).unwrap();
    assert_eq!(written.tensors["w"].to_f64_vec().unwrap(), [1.0 / 1024.0]);
    fs::write(&spec, edit(&format!(r#","anchor_bank_digest":"{id}""#))).unwrap();
    fs::write(&bank, r#"{"dim":1,"samples":[[1],[8]]}"#).unwrap();
    let replay = run("same-bank", true);
    assert_eq!(replay.exit().code(), 0, "{}", replay.as_str());
    assert_eq!(
        replay.tree().get("result").unwrap().get("patch_id"),
        result.get("patch_id")
    );
    assert_eq!(fs::read(&output).unwrap(), bytes);

    let stack_json = |item: &str, pin: &str| {
        format!(
            r#"{{"probe_tensor":"w","max_abs_threshold":0.00146484375,"patches":[{item}]{pin}}}"#
        )
    };
    let pin = format!(r#","anchor_bank_digest":"{id}""#);
    fs::write(&stack, stack_json(&edit(&pin), "")).unwrap();
    fs::write(&output, b"must be replaced").unwrap();
    for verb in ["weights.compose", "weights.bisect"] {
        let reply = submit(verb, "same-stack", true);
        assert_eq!(reply.exit().code(), 0, "{}", reply.as_str());
        let value = reply.tree().get("result").unwrap();
        let schema = lookup_schema(&format!("frob.{verb}.out/1")).unwrap();
        Schema::compile(Tree::parse(schema.as_bytes()).unwrap())
            .unwrap()
            .validate(value)
            .unwrap();
        assert_eq!(
            value.get("anchor_bank_digest").and_then(Tree::as_str),
            Some(id)
        );
        if verb == "weights.compose" {
            assert_eq!(
                value
                    .get("patch_ids")
                    .and_then(Tree::as_array)
                    .unwrap()
                    .first(),
                result.get("patch_id")
            );
            assert_eq!(
                value.get("max_anchor_leakage").and_then(Tree::as_f64),
                Some(1.0 / 128.0)
            );
            assert_eq!(fs::read(&output).unwrap(), bytes);
        } else {
            assert_eq!(value.get("offending_index"), Some(&Tree::Null));
        }
        assert_eq!(
            submit(verb, "missing-stack-bank", false).refusal_code(),
            Some("FROB-REF-802")
        );
    }

    // The swapped bank would write the same weights. Keep a distinct sentinel.
    fs::write(&output, b"unchanged").unwrap();
    fs::write(&bank, r#"{"dim":1,"samples":[[4],[7]]}"#).unwrap();
    assert_eq!(run("other-bank", true).refusal_code(), Some("FROB-REF-503"));
    for verb in ["weights.compose", "weights.bisect"] {
        assert_eq!(
            submit(verb, "swapped-stack", true).refusal_code(),
            Some("FROB-REF-503")
        );
    }
    fs::write(&stack, stack_json(&edit(""), &pin)).unwrap();
    assert_eq!(
        submit("weights.bisect", "stack-pin", true).refusal_code(),
        Some("FROB-REF-503")
    );
    fs::write(&stack, stack_json(&edit(""), "")).unwrap();
    let unprotected = submit("weights.bisect", "raw-stack", false);
    let raw = unprotected.tree().get("result").unwrap();
    assert_eq!(raw.get("offending_index").and_then(Tree::as_int53), Some(0));
    assert_eq!(raw.get("excision_restores_pass"), Some(&Tree::Bool(true)));
    assert!(raw.get("anchor_bank_digest").is_none());
    assert_eq!(
        run("absent-bank", false).refusal_code(),
        Some("FROB-REF-802")
    );
    fs::write(&bank, r#"{"dim":2,"samples":[[1],[8]]}"#).unwrap();
    assert_eq!(run("wrong-dim", true).refusal_code(), Some("FROB-REF-802"));
    for count in [1, 3] {
        fs::write(
            &bank,
            format!(r#"{{"samples":[[1],[8]],"batches":[{{"label":"initial","count":{count}}}]}}"#),
        )
        .unwrap();
        assert_eq!(
            run(&format!("bad-split-{count}"), true).refusal_code(),
            Some("FROB-REF-802")
        );
    }
    let wide = vec!["0"; 6000].join(",");
    fs::write(&bank, format!(r#"{{"samples":[[{wide}]]}}"#)).unwrap();
    assert_eq!(run("wide-bank", true).refusal_code(), Some("FROB-REF-802"));
    assert_eq!(fs::read(&output).unwrap(), b"unchanged");
}

#[cfg(feature = "handlers")]
#[test]
fn live_weights_inspect_patch_and_diff_roundtrip() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};

    let tmp = bank_test_dir("weights_roundtrip");
    let base_path = tmp.join("base.safetensors");
    let patched_path = tmp.join("patched.safetensors");
    let spec_path = tmp.join("patch_spec.json");

    let mut tensors = BTreeMap::new();
    tensors.insert(
        "head.w1".to_owned(),
        TensorData::from_f64(vec![2, 2], &[1.0, 0.0, 0.0, 1.0], TensorDtype::F32).unwrap(),
    );
    let archive = SafeTensorsArchive {
        tensors,
        metadata: BTreeMap::new(),
    };
    fs::write(&base_path, archive.encode_canonical().unwrap()).unwrap();
    fs::write(
        &spec_path,
        br#"{"operator":"AnalyticalWeightCompile","slot_name":"ackermann_cap","module_kind":"AckermannSteerRate"}"#,
    )
    .unwrap();

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for name in [
        "weights.inspect",
        "weights.patch",
        "weights.diff",
        "weights.eval",
        "weights.promote",
    ] {
        let entry = lookup(name).unwrap();
        let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
        let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
        schemas.insert(
            name.to_owned(),
            InputSchema::compile_for(entry, &merged, registry).unwrap(),
        );
    }
    let pipeline = Pipeline::new(VERBS.to_vec(), schemas.clone(), registry.clone());
    let runner = InProcess::new(pipeline, handler_table()).with_store_path(scratch_meter_store());
    let cx = DispatchCx::new();

    let exec = |verb: &str, args: Tree| {
        let mut stream = runner.submit(&cx, &Request::new(verb, args)).unwrap();
        match stream.next_frame(&cx).unwrap().unwrap() {
            Frame::Envelope(env) => env,
            Frame::Progress(_) => panic!("unexpected progress frame"),
        }
    };

    // 1. weights.inspect
    let env_insp = exec(
        "weights.inspect",
        Tree::Obj(vec![(
            "path".into(),
            Tree::Str(base_path.to_string_lossy().into_owned()),
        )]),
    );
    assert_eq!(
        env_insp.exit().code(),
        0,
        "inspect failed: {}",
        env_insp.as_str()
    );
    assert!(env_insp.as_str().contains("\"tensor_count\":1"));

    // 2. weights.patch (AnalyticalWeightCompile)
    let env_patch = exec(
        "weights.patch",
        Tree::Obj(vec![
            (
                "weight".into(),
                Tree::Str(base_path.to_string_lossy().into_owned()),
            ),
            (
                "spec".into(),
                Tree::Str(spec_path.to_string_lossy().into_owned()),
            ),
            (
                "out".into(),
                Tree::Str(patched_path.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wp-test-1".into())),
        ]),
    );
    assert_eq!(
        env_patch.exit().code(),
        0,
        "patch failed: {}",
        env_patch.as_str()
    );
    assert!(env_patch.as_str().contains("AnalyticalWeightCompile"));

    // 3. weights.diff
    let env_diff = exec(
        "weights.diff",
        Tree::Obj(vec![
            (
                "parent".into(),
                Tree::Str(base_path.to_string_lossy().into_owned()),
            ),
            (
                "child".into(),
                Tree::Str(patched_path.to_string_lossy().into_owned()),
            ),
        ]),
    );
    assert_eq!(
        env_diff.exit().code(),
        0,
        "diff failed: {}",
        env_diff.as_str()
    );
    assert!(env_diff.as_str().contains("ackermann_cap"));

    // 4. Live UWSP-04 production unavailability (FROB-REF-724 per VERBS-weights) + explicit interim
    //    harness weights.eval (Stages 1..4) and weights.promote (Stage 5 + frob.cert/1 bundle).
    let patch_id = env_patch
        .tree()
        .get("result")
        .and_then(|r| r.get("patch_id"))
        .and_then(Tree::as_str)
        .expect("patch_id from weights.patch")
        .to_owned();
    let sealed_digest = "d".repeat(64);
    let suite_path = tmp.join("gauntlet_suite.json");
    fs::write(
        &suite_path,
        format!(
            r#"{{
                "suite": "split-mu-ackermann",
                "parent_weight": "{}",
                "patched_weight": "{}",
                "patch_id": "{}",
                "sealed_held_out_digest": "{}",
                "params_total": 256,
                "params_modified": 4,
                "edit_dof": 4,
                "params_appended": 0,
                "ulp_fidelity_ratio": 0.99,
                "anchor_leakage": 0.0001,
                "eps_leak": 0.01,
                "symmetry_defect": 0.0001,
                "eps_sym": 0.01,
                "alpha_den": 20,
                "max_regression": 0.005,
                "paired_outcomes": [
                    {{"baseline_error":0.8,"patched_error":0.1}},
                    {{"baseline_error":0.8,"patched_error":0.1}},
                    {{"baseline_error":0.8,"patched_error":0.1}},
                    {{"baseline_error":0.8,"patched_error":0.1}},
                    {{"baseline_error":0.8,"patched_error":0.1}},
                    {{"baseline_error":0.8,"patched_error":0.1}},
                    {{"baseline_error":0.8,"patched_error":0.1}},
                    {{"baseline_error":0.8,"patched_error":0.1}},
                    {{"baseline_error":0.8,"patched_error":0.1}},
                    {{"baseline_error":0.8,"patched_error":0.1}},
                    {{"baseline_error":0.8,"patched_error":0.1}},
                    {{"baseline_error":0.8,"patched_error":0.1}}
                ],
                "held_out_outcomes": [
                    {{"baseline_error":0.5,"patched_error":0.2}},
                    {{"baseline_error":0.5,"patched_error":0.2}},
                    {{"baseline_error":0.5,"patched_error":0.2}},
                    {{"baseline_error":0.5,"patched_error":0.2}}
                ],
                "cosmetic_twin_margins": [0.9, 0.85],
                "physical_safe_margins": [-0.4, -0.5],
                "trigger_threshold": 0.5,
                "repaired_mcw_activations": [[0.5, -0.2, 0.1]]
            }}"#,
            base_path.display(),
            patched_path.display(),
            patch_id,
            sealed_digest
        ),
    )
    .unwrap();

    let bank_path = tmp.join("anchor_bank.json");
    let receipt_path = tmp.join("eval_receipt.json");
    let cert_path = tmp.join("patch_audit.frobcert");
    fs::write(&bank_path, r#"{"dim":3,"samples":[[1.0,0.0,0.0]]}"#).unwrap();

    // 4a. Default production posture keeps weights.eval and weights.promote unavailable (FROB-REF-724).
    frob_verbs::weights_harness::with_weights_gauntlet_env_override(Some(None), || {
        let cap_eval =
            frob_verbs::operator::capabilities_report(&handler_table(), Some("weights.eval"));
        assert_eq!(
            cap_eval
                .get("capabilities")
                .and_then(Tree::as_array)
                .and_then(|a| a.first())
                .and_then(|r| r.get("linked"))
                .and_then(Tree::as_bool),
            Some(false)
        );
        let prod_runner = InProcess::new(
            Pipeline::new(VERBS.to_vec(), schemas.clone(), registry.clone()),
            handler_table(),
        )
        .with_store_path(scratch_meter_store());
        let mut s_eval = prod_runner
            .submit(
                &cx,
                &Request::new(
                    "weights.eval",
                    Tree::Obj(vec![
                        (
                            "weight".into(),
                            Tree::Str(patched_path.to_string_lossy().into_owned()),
                        ),
                        (
                            "suite".into(),
                            Tree::Str(suite_path.to_string_lossy().into_owned()),
                        ),
                        ("idempotency_key".into(), Tree::Str("we-prod-724".into())),
                    ]),
                ),
            )
            .unwrap();
        let Frame::Envelope(env_unavail) = s_eval.next_frame(&cx).unwrap().unwrap() else {
            panic!("expected envelope");
        };
        assert_eq!(env_unavail.exit().code(), 5);
        assert_eq!(env_unavail.refusal_code(), Some("FROB-REF-724"));
    });

    // 4b. Misspelled interim harness env var must refuse with FROB-REF-802.
    frob_verbs::weights_harness::with_weights_gauntlet_env_override(
        Some(Some("interim-typo")),
        || {
            let typo_runner = InProcess::new(
                Pipeline::new(VERBS.to_vec(), schemas.clone(), registry.clone()),
                handler_table(),
            )
            .with_store_path(scratch_meter_store());
            let mut s_typo = typo_runner
                .submit(
                    &cx,
                    &Request::new(
                        "weights.eval",
                        Tree::Obj(vec![
                            (
                                "weight".into(),
                                Tree::Str(patched_path.to_string_lossy().into_owned()),
                            ),
                            (
                                "suite".into(),
                                Tree::Str(suite_path.to_string_lossy().into_owned()),
                            ),
                            ("idempotency_key".into(), Tree::Str("we-typo-802".into())),
                        ]),
                    ),
                )
                .unwrap();
            let Frame::Envelope(env_typo) = s_typo.next_frame(&cx).unwrap().unwrap() else {
                panic!("expected envelope");
            };
            assert_eq!(env_typo.exit().code(), 3);
            assert_eq!(env_typo.refusal_code(), Some("FROB-REF-802"));
        },
    );

    // 4c. Explicit interim harness exercises weights.eval -> bound eval_receipt -> weights.promote.
    frob_verbs::weights_harness::with_weights_gauntlet_env_override(
        Some(Some(frob_verbs::weights_harness::INTERIM_GAUNTLET_VALUE)),
        || {
            let interim_runner = InProcess::new(
                Pipeline::new(VERBS.to_vec(), schemas, registry.clone()),
                handler_table(),
            )
            .with_store_path(scratch_meter_store());
            let exec_i = |verb: &str, args: Tree| {
                let mut stream = interim_runner
                    .submit(&cx, &Request::new(verb, args))
                    .unwrap();
                match stream.next_frame(&cx).unwrap().unwrap() {
                    Frame::Envelope(env) => env,
                    Frame::Progress(_) => panic!("unexpected progress frame"),
                }
            };
            let env_eval = exec_i(
                "weights.eval",
                Tree::Obj(vec![
                    (
                        "weight".into(),
                        Tree::Str(patched_path.to_string_lossy().into_owned()),
                    ),
                    (
                        "suite".into(),
                        Tree::Str(suite_path.to_string_lossy().into_owned()),
                    ),
                    (
                        "out_receipt".into(),
                        Tree::Str(receipt_path.to_string_lossy().into_owned()),
                    ),
                    ("idempotency_key".into(), Tree::Str("we-test-1".into())),
                ]),
            );
            assert_eq!(
                env_eval.exit().code(),
                0,
                "weights.eval failed: {}",
                env_eval.as_str()
            );
            let eval_out_schema = Schema::compile(
                Tree::parse(lookup_schema("frob.weights.eval.out/1").unwrap().as_bytes()).unwrap(),
            )
            .unwrap();
            let eval_res = env_eval.tree().get("result").expect("eval result");
            eval_out_schema
                .validate(eval_res)
                .expect("weights.eval output must validate against frob.weights.eval.out/1");
            assert_eq!(eval_res.get("passed").and_then(Tree::as_bool), Some(true));
            assert_eq!(eval_res.get("interim").and_then(Tree::as_bool), Some(true));
            assert_eq!(
                eval_res.get("replay_measured").and_then(Tree::as_bool),
                Some(true)
            );

            let promote = |target: &std::path::Path, key: &str| {
                exec_i(
                    "weights.promote",
                    Tree::Obj(vec![
                        (
                            "patch".into(),
                            Tree::Str(suite_path.to_string_lossy().into_owned()),
                        ),
                        (
                            "anchor_bank".into(),
                            Tree::Str(target.to_string_lossy().into_owned()),
                        ),
                        (
                            "eval_receipt".into(),
                            Tree::Str(receipt_path.to_string_lossy().into_owned()),
                        ),
                        (
                            "out_cert".into(),
                            Tree::Str(cert_path.to_string_lossy().into_owned()),
                        ),
                        ("idempotency_key".into(), Tree::Str(key.into())),
                    ]),
                )
            };
            // Replay alone cannot certify the existing three-coordinate sample.
            let original = fs::read(&bank_path).unwrap();
            let denied = promote(&bank_path, "wp-no-measurement");
            assert_eq!(
                denied.refusal_code(),
                Some("FROB-REF-503"),
                "{}",
                denied.as_str()
            );
            assert!(
                denied
                    .as_str()
                    .contains("promote_gauntlet.anchor_measurement")
            );
            assert_eq!(fs::read(&bank_path).unwrap(), original);
            let ledger = frob_weights::store::store_dir_for_bank(&bank_path).unwrap();
            assert!(!ledger.join("head.json").exists() && !cert_path.exists());

            let bootstrap = tmp.join("bootstrap.json");
            fs::write(&bootstrap, r#"{"dim":3,"samples":[]}"#).unwrap();
            let env_promo = promote(&bootstrap, "wp-promo-1");
            assert_eq!(
                env_promo.exit().code(),
                0,
                "weights.promote failed: {}",
                env_promo.as_str()
            );
            let promo_out_schema = Schema::compile(
                Tree::parse(
                    lookup_schema("frob.weights.promote.out/1")
                        .unwrap()
                        .as_bytes(),
                )
                .unwrap(),
            )
            .unwrap();
            let promo_res = env_promo.tree().get("result").expect("promote result");
            promo_out_schema
                .validate(promo_res)
                .expect("weights.promote output must validate against frob.weights.promote.out/1");
            let cert_bytes = fs::read_to_string(&cert_path).expect("cert bundle written");
            assert!(cert_bytes.contains("\"kind\":\"weight-patch-audit\""));
            assert!(cert_bytes.contains("\"claim_carries_interim\":true"));
            assert!(cert_bytes.contains("\"execution_authorized\":false"));
            let replay = promote(&bootstrap, "wp-promo-1");
            assert_eq!(replay.exit().code(), 0, "{}", replay.as_str());
            assert_eq!(fs::read_to_string(&cert_path).unwrap(), cert_bytes);
            let current = frob_weights::store::open_authoritative_bank(&bootstrap, false).unwrap();
            assert_eq!(current.generation, 1);
            assert_eq!(current.bank.samples(), &[vec![0.5, -0.2, 0.1]]);
        },
    );
}

#[cfg(feature = "handlers")]
#[test]
fn live_weights_compose_reports_real_cosine_and_procrustes_enforces_509() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};

    let tmp = std::env::temp_dir().join(format!("frob_verbs_weights_reg_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp);
    let base_path = tmp.join("base.safetensors");
    let mut tensors = BTreeMap::new();
    tensors.insert(
        "w".to_owned(),
        TensorData::from_f64(vec![1, 2], &[1.0, 1.0], TensorDtype::F64).unwrap(),
    );
    let archive = SafeTensorsArchive {
        tensors,
        metadata: BTreeMap::new(),
    };
    fs::write(&base_path, archive.encode_canonical().unwrap()).unwrap();

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for name in ["weights.compose", "weights.patch"] {
        let entry = lookup(name).unwrap();
        let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
        let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
        schemas.insert(
            name.to_owned(),
            InputSchema::compile_for(entry, &merged, registry).unwrap(),
        );
    }
    let pipeline = Pipeline::new(VERBS.to_vec(), schemas, registry.clone());
    let runner = InProcess::new(pipeline, handler_table()).with_store_path(scratch_meter_store());
    let cx = DispatchCx::new();

    let exec = |verb: &str, args: Tree| {
        let mut stream = runner.submit(&cx, &Request::new(verb, args)).unwrap();
        match stream.next_frame(&cx).unwrap().unwrap() {
            Frame::Envelope(env) => env,
            Frame::Progress(_) => panic!("unexpected progress frame"),
        }
    };

    // 1. Compose two RankKCausalEdit patches with exact cosine overlap 0.2 (must NOT report 0.0!).
    let p1 = tmp.join("p1.json");
    let p2 = tmp.join("p2.json");
    fs::write(
        &p1,
        br#"{"operator":"RankKCausalEdit","tensor":"w","u":[[1.0]],"sigma":[0.5],"v":[[1.0],[0.0]]}"#,
    )
    .unwrap();
    fs::write(
        &p2,
        format!(
            r#"{{"operator":"RankKCausalEdit","tensor":"w","u":[[1.0]],"sigma":[0.5],"v":[[0.2],[{}]]}}"#,
            0.96_f64.sqrt()
        ),
    )
    .unwrap();
    let csv = format!("{},{}", p1.display(), p2.display());
    let env_ok = exec(
        "weights.compose",
        Tree::Obj(vec![
            (
                "weight".into(),
                Tree::Str(base_path.to_string_lossy().into_owned()),
            ),
            ("patches".into(), Tree::Str(csv.clone())),
            ("max_cosine".into(), Tree::Str("0.25".into())),
            ("idempotency_key".into(), Tree::Str("wc-reg-1".into())),
        ]),
    );
    assert_eq!(
        env_ok.exit().code(),
        0,
        "compose failed: {}",
        env_ok.as_str()
    );
    let cos_val = env_ok
        .tree()
        .get("result")
        .and_then(|r| r.get("max_trigger_cosine"))
        .and_then(Tree::as_f64)
        .expect("numeric max_trigger_cosine");
    assert!(
        (cos_val - 0.2).abs() < 1e-9,
        "expected real cosine 0.2, got {cos_val}"
    );

    // Same pair refused with FROB-REF-506 when threshold is 0.1.
    let env_506 = exec(
        "weights.compose",
        Tree::Obj(vec![
            (
                "weight".into(),
                Tree::Str(base_path.to_string_lossy().into_owned()),
            ),
            ("patches".into(), Tree::Str(csv)),
            ("max_cosine".into(), Tree::Str("0.1".into())),
            ("idempotency_key".into(), Tree::Str("wc-reg-2".into())),
        ]),
    );
    assert_eq!(env_506.exit().code(), 3);
    assert_eq!(env_506.refusal_code(), Some("FROB-REF-506"));

    // 2. Empirical Procrustes symmetry_mode enforces FROB-REF-509 on twisted pairs (never silently skipped).
    let proc_spec = tmp.join("procrustes_bad.json");
    fs::write(
        &proc_spec,
        br#"{
            "operator":"RankKCausalEdit",
            "tensor":"w",
            "u":[[1.0]],
            "sigma":[0.5],
            "v":[[1.0],[0.0]],
            "out_signs":[1.0],
            "max_defect":0.05,
            "z_pairs":[[1.0,0.0],[0.0,1.0],[1.0,1.0]],
            "z_flip_pairs":[[0.2,0.9],[0.8,-0.1],[-0.5,0.4]]
        }"#,
    )
    .unwrap();
    let env_509 = exec(
        "weights.patch",
        Tree::Obj(vec![
            (
                "weight".into(),
                Tree::Str(base_path.to_string_lossy().into_owned()),
            ),
            (
                "spec".into(),
                Tree::Str(proc_spec.to_string_lossy().into_owned()),
            ),
            (
                "symmetry_mode".into(),
                Tree::Str("empirical-procrustes".into()),
            ),
            ("idempotency_key".into(), Tree::Str("wp-reg-1".into())),
        ]),
    );
    assert_eq!(env_509.exit().code(), 3, "got: {}", env_509.as_str());
    assert_eq!(env_509.refusal_code(), Some("FROB-REF-509"));
    assert!(env_509.as_str().contains("underdetermined"));

    // The same exact fit must only admit a patch if the held-out clips agree.
    let run_mirror = |name: &str, held: &str| {
        let path = tmp.join(format!("{name}.json"));
        fs::write(
            &path,
            format!(
                r#"{{
            "operator":"RankKCausalEdit","tensor":"w",
            "u":[[1]],"sigma":[0.5],"v":[[0],[1]],"out_signs":[1],
            "fit_clip_ids":["a","b","c","d","e","f","g","h"],
            "z_pairs":[[1,0],[-1,0],[0,1],[0,-1],[2,0],[-2,0],[0,2],[0,-2]],
            "z_flip_pairs":[[-1,0],[1,0],[0,1],[0,-1],[-2,0],[2,0],[0,2],[0,-2]],
            "held_out_clip_ids":["u","v","w"],"shuffle_seed":81,
            "z_held_out":[[3,2],[2,-3],[4,5]],"z_flip_held_out":{held}
        }}"#
            ),
        )
        .unwrap();
        exec(
            "weights.patch",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(base_path.to_string_lossy().into_owned()),
                ),
                (
                    "spec".into(),
                    Tree::Str(path.to_string_lossy().into_owned()),
                ),
                (
                    "symmetry_mode".into(),
                    Tree::Str("empirical-procrustes".into()),
                ),
                ("idempotency_key".into(), Tree::Str(name.into())),
            ]),
        )
    };
    let ok = run_mirror("mirror-exact", "[[-3,2],[-2,-3],[-4,5]]");
    assert_eq!(ok.exit().code(), 0, "{}", ok.as_str());
    let tree = ok.tree();
    let diagnostic = tree.get("result").unwrap().get("mirror_fit").unwrap();
    for field in ["fit_defect", "held_out_defect", "involution_defect"] {
        assert!(diagnostic.get(field).unwrap().as_f64().unwrap() < 1e-12);
    }
    assert!(diagnostic.get("shuffled_defect").unwrap().as_f64().unwrap() > 0.1);
    let bad = run_mirror("mirror-false", "[[3,2],[2,-3],[4,5]]");
    assert_eq!(bad.refusal_code(), Some("FROB-REF-509"));
    assert!(bad.as_str().contains("defect-over-tolerance"));
    assert!(bad.as_str().contains("output-reynolds"));
}

#[cfg(feature = "handlers")]
#[test]
fn live_weights_patch_wires_dormant_507_cosmetic_508_and_eval_accepts_weight_id_arg() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};

    let tmp =
        std::env::temp_dir().join(format!("frob_verbs_weights_wave_e_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp);
    let base_path = tmp.join("base.safetensors");
    let mut tensors = BTreeMap::new();
    tensors.insert(
        "w_in".to_owned(),
        TensorData::from_f64(vec![2, 2], &[1.0, 0.0, 0.0, 1.0], TensorDtype::F64).unwrap(),
    );
    tensors.insert(
        "w_out".to_owned(),
        TensorData::from_f64(vec![2, 2], &[1.0, 0.0, 0.0, 1.0], TensorDtype::F64).unwrap(),
    );
    let archive = SafeTensorsArchive {
        tensors,
        metadata: BTreeMap::new(),
    };
    let wid = archive.compute_weight_id();
    fs::write(&base_path, archive.encode_canonical().unwrap()).unwrap();

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for name in ["weights.patch", "weights.eval"] {
        let entry = lookup(name).unwrap();
        let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
        let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
        schemas.insert(
            name.to_owned(),
            InputSchema::compile_for(entry, &merged, registry).unwrap(),
        );
    }
    let pipeline = Pipeline::new(VERBS.to_vec(), schemas.clone(), registry.clone());
    let runner = InProcess::new(pipeline, handler_table()).with_store_path(scratch_meter_store());
    let cx = DispatchCx::new();

    let exec = |verb: &str, args: Tree| {
        let mut stream = runner.submit(&cx, &Request::new(verb, args)).unwrap();
        match stream.next_frame(&cx).unwrap().unwrap() {
            Frame::Envelope(env) => env,
            Frame::Progress(_) => panic!("unexpected progress frame"),
        }
    };

    // 1. DormantNeuronInject without dormancy_receipt refuses FROB-REF-507 (operator is parsed).
    let dormant_spec = tmp.join("dormant_no_receipt.json");
    fs::write(
        &dormant_spec,
        br#"{"operator":"DormantNeuronInject","tensor_in":"w_in","tensor_out":"w_out","neuron_indices":[0],"trigger_weights":[[1.0,0.0]],"trigger_biases":[-0.5],"action_deltas":[[0.2,-0.1]]}"#,
    )
    .unwrap();
    let env_507 = exec(
        "weights.patch",
        Tree::Obj(vec![
            (
                "weight".into(),
                Tree::Str(base_path.to_string_lossy().into_owned()),
            ),
            (
                "spec".into(),
                Tree::Str(dormant_spec.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wp-507-1".into())),
        ]),
    );
    assert_eq!(env_507.exit().code(), 3, "got: {}", env_507.as_str());
    assert_eq!(env_507.refusal_code(), Some("FROB-REF-507"));

    // 2. SafeResidualSlot with cosmetic-overfit trigger refuses FROB-REF-508 live through CLI.
    let cosmetic_spec = tmp.join("cosmetic_overfit.json");
    fs::write(
        &cosmetic_spec,
        br#"{
            "operator":"SafeResidualSlot",
            "slot_name":"texture_trigger",
            "trigger_weights":[[0.0,1.0]],
            "trigger_biases":[-0.5],
            "action_deltas":[[0.2],[0.0]],
            "cosmetic_failure_twins":[[1.0,1.0],[1.0,-1.0]],
            "physical_safe_twins":[[0.0,1.0],[0.0,-1.0]],
            "min_cosmetic_margin":0.1
        }"#,
    )
    .unwrap();
    let env_508 = exec(
        "weights.patch",
        Tree::Obj(vec![
            (
                "weight".into(),
                Tree::Str(base_path.to_string_lossy().into_owned()),
            ),
            (
                "spec".into(),
                Tree::Str(cosmetic_spec.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wp-508-1".into())),
        ]),
    );
    assert_eq!(env_508.exit().code(), 3, "got: {}", env_508.as_str());
    assert_eq!(env_508.refusal_code(), Some("FROB-REF-508"));

    // 3. weights.eval --weight w:<64hex> refuses missing identities (no synthesis) and marks
    //    absent replay_layer as unmeasured/failing rather than zero drift.
    let suite_missing_ids = tmp.join("suite_missing_ids.json");
    fs::write(
        &suite_missing_ids,
        r#"{
            "suite":"id-override-check",
            "paired_outcomes":[{"baseline_error":0.8,"patched_error":0.1}],
            "held_out_outcomes":[{"baseline_error":0.5,"patched_error":0.2}]
        }"#,
    )
    .unwrap();
    let suite_explicit_ids = tmp.join("suite_explicit_ids.json");
    fs::write(
        &suite_explicit_ids,
        format!(
            r#"{{
                "suite":"id-override-check",
                "parent_weight_id":"w:{}",
                "patch_id":"wp:{}",
                "sealed_held_out_digest":"{}",
                "paired_outcomes":[{{"baseline_error":0.8,"patched_error":0.1}}],
                "held_out_outcomes":[{{"baseline_error":0.5,"patched_error":0.2}}],
                "cosmetic_twin_margins":[0.9],
                "physical_safe_margins":[-0.4]
            }}"#,
            "1".repeat(64),
            "2".repeat(64),
            "3".repeat(64)
        ),
    )
    .unwrap();
    frob_verbs::weights_harness::with_weights_gauntlet_env_override(
        Some(Some(frob_verbs::weights_harness::INTERIM_GAUNTLET_VALUE)),
        || {
            let interim_runner = InProcess::new(
                Pipeline::new(VERBS.to_vec(), schemas, registry.clone()),
                handler_table(),
            )
            .with_store_path(scratch_meter_store());
            let exec_i = |verb: &str, args: Tree| {
                let mut stream = interim_runner
                    .submit(&cx, &Request::new(verb, args))
                    .unwrap();
                match stream.next_frame(&cx).unwrap().unwrap() {
                    Frame::Envelope(env) => env,
                    Frame::Progress(_) => panic!("unexpected progress frame"),
                }
            };
            let env_missing = exec_i(
                "weights.eval",
                Tree::Obj(vec![
                    ("weight".into(), Tree::Str(wid.as_str().to_owned())),
                    (
                        "suite".into(),
                        Tree::Str(suite_missing_ids.to_string_lossy().into_owned()),
                    ),
                    ("idempotency_key".into(), Tree::Str("we-wid-miss".into())),
                ]),
            );
            assert_eq!(env_missing.exit().code(), 3);
            assert_eq!(env_missing.refusal_code(), Some("FROB-REF-802"));

            let env_eval = exec_i(
                "weights.eval",
                Tree::Obj(vec![
                    ("weight".into(), Tree::Str(wid.as_str().to_owned())),
                    (
                        "suite".into(),
                        Tree::Str(suite_explicit_ids.to_string_lossy().into_owned()),
                    ),
                    ("idempotency_key".into(), Tree::Str("we-wid-1".into())),
                ]),
            );
            assert_eq!(
                env_eval.exit().code(),
                0,
                "weights.eval with w:<hex> failed: {}",
                env_eval.as_str()
            );
            let res = env_eval.tree().get("result").expect("result");
            assert_eq!(
                res.get("weight_id").and_then(Tree::as_str),
                Some(wid.as_str())
            );
            assert_eq!(
                res.get("replay_measured").and_then(Tree::as_bool),
                Some(false)
            );
            assert_eq!(res.get("passed").and_then(Tree::as_bool), Some(false));
        },
    );
}

#[cfg(feature = "handlers")]
#[test]
fn weights_compose_enforces_kill_wsp_brick_and_symlink_out_and_inspect_dir_refused() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};

    let tmp =
        std::env::temp_dir().join(format!("frob_verbs_weights_step13_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let base_path = tmp.join("base.safetensors");
    let mut tensors = BTreeMap::new();
    tensors.insert(
        "head.weight".to_owned(),
        TensorData::from_f64(vec![2, 2], &[1.0, 0.0, 0.0, 1.0], TensorDtype::F64).unwrap(),
    );
    fs::write(
        &base_path,
        SafeTensorsArchive {
            tensors,
            metadata: BTreeMap::new(),
        }
        .encode_canonical()
        .unwrap(),
    )
    .unwrap();

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for name in [
        "weights.inspect",
        "weights.diff",
        "weights.xray",
        "weights.patch",
        "weights.compose",
        "weights.bisect",
    ] {
        let entry = lookup(name).unwrap();
        let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
        let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
        schemas.insert(
            name.to_owned(),
            InputSchema::compile_for(entry, &merged, registry).unwrap(),
        );
    }
    let pipeline = Pipeline::new(VERBS.to_vec(), schemas, registry.clone());
    let runner = InProcess::new(pipeline, handler_table()).with_store_path(scratch_meter_store());
    let cx = DispatchCx::new();

    let exec = |verb: &str, args: Tree| {
        let mut stream = runner.submit(&cx, &Request::new(verb, args)).unwrap();
        match stream.next_frame(&cx).unwrap().unwrap() {
            Frame::Envelope(env) => env,
            Frame::Progress(_) => panic!("unexpected progress frame"),
        }
    };

    // 1. weights.compose MUST honor target_scope=Backbone + kill_wsp_brick_active=true (FROB-REF-510).
    let kill_patch = tmp.join("kill_backbone.json");
    fs::write(
        &kill_patch,
        br#"{
            "operator":"RankKCausalEdit",
            "tensor":"head.weight",
            "target_scope":"Backbone",
            "kill_wsp_brick_active":true,
            "u":[[1.0],[0.0]],
            "sigma":[0.2],
            "v":[[1.0],[0.0]]
        }"#,
    )
    .unwrap();
    let env_comp_510 = exec(
        "weights.compose",
        Tree::Obj(vec![
            (
                "weight".into(),
                Tree::Str(base_path.to_string_lossy().into_owned()),
            ),
            (
                "patches".into(),
                Tree::Str(kill_patch.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wc-510-1".into())),
        ]),
    );
    assert_eq!(env_comp_510.refusal_code(), Some("FROB-REF-510"));

    // 2. weights.inspect refuses a directory path cleanly with FROB-REF-802.
    let env_dir = exec(
        "weights.inspect",
        Tree::Obj(vec![(
            "path".into(),
            Tree::Str(tmp.to_string_lossy().into_owned()),
        )]),
    );
    assert_eq!(env_dir.refusal_code(), Some("FROB-REF-802"));

    // 3. weights.xray forwards anchor_spectral_floor into agent_brief_json.
    let xray_spec = tmp.join("xray_floor.json");
    fs::write(
        &xray_spec,
        br#"{"fail_traces":[[1.0,0.0],[0.0,1.0]],"pass_traces":[[0.0,0.0],[0.0,0.0]],"anchor_spectral_floor":0.042}"#,
    )
    .unwrap();
    let env_xray = exec(
        "weights.xray",
        Tree::Obj(vec![
            (
                "weight".into(),
                Tree::Str(base_path.to_string_lossy().into_owned()),
            ),
            (
                "spec".into(),
                Tree::Str(xray_spec.to_string_lossy().into_owned()),
            ),
        ]),
    );
    assert_eq!(env_xray.exit().code(), 0, "got: {}", env_xray.as_str());
    assert!(env_xray.as_str().contains("4.200000e-2"));

    // 4. weights.patch refuses overwriting an existing symlink --out path.
    #[cfg(unix)]
    {
        let victim = tmp.join("victim.txt");
        fs::write(&victim, b"do-not-overwrite").unwrap();
        let sym_out = tmp.join("patched_sym.safetensors");
        std::os::unix::fs::symlink(&victim, &sym_out).unwrap();
        let ok_patch = tmp.join("ok_patch.json");
        fs::write(
            &ok_patch,
            br#"{
                "operator":"RankKCausalEdit",
                "tensor":"head.weight",
                "u":[[1.0],[0.0]],
                "sigma":[0.2],
                "v":[[1.0],[0.0]]
            }"#,
        )
        .unwrap();
        let env_sym = exec(
            "weights.patch",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(base_path.to_string_lossy().into_owned()),
                ),
                (
                    "spec".into(),
                    Tree::Str(ok_patch.to_string_lossy().into_owned()),
                ),
                (
                    "out".into(),
                    Tree::Str(sym_out.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("wp-sym-1".into())),
            ]),
        );
        assert_eq!(env_sym.refusal_code(), Some("FROB-REF-802"));
        assert_eq!(fs::read_to_string(&victim).unwrap(), "do-not-overwrite");

        // 4b. weights.inspect and weights.diff must also refuse symlink inputs with FROB-REF-802.
        let sym_in = tmp.join("base_sym.safetensors");
        std::os::unix::fs::symlink(&base_path, &sym_in).unwrap();
        let env_insp_sym = exec(
            "weights.inspect",
            Tree::Obj(vec![(
                "path".into(),
                Tree::Str(sym_in.to_string_lossy().into_owned()),
            )]),
        );
        assert_eq!(env_insp_sym.refusal_code(), Some("FROB-REF-802"));

        let env_diff_sym = exec(
            "weights.diff",
            Tree::Obj(vec![
                (
                    "parent".into(),
                    Tree::Str(sym_in.to_string_lossy().into_owned()),
                ),
                (
                    "child".into(),
                    Tree::Str(base_path.to_string_lossy().into_owned()),
                ),
            ]),
        );
        assert_eq!(env_diff_sym.refusal_code(), Some("FROB-REF-802"));
    }

    // 5. weights.bisect enforces target_scope + kill_wsp_brick_active (FROB-REF-510) on every stack item.
    let bisect_stack = tmp.join("bisect_kill.json");
    fs::write(
        &bisect_stack,
        br#"{
            "probe_tensor":"head.weight",
            "max_abs_threshold":10.0,
            "patches":[{
                "operator":"RankKCausalEdit",
                "tensor":"head.weight",
                "target_scope":"Backbone",
                "kill_wsp_brick_active":true,
                "u":[[1.0],[0.0]],
                "sigma":[0.2],
                "v":[[1.0],[0.0]]
            }]
        }"#,
    )
    .unwrap();
    let env_bisect_kill = exec(
        "weights.bisect",
        Tree::Obj(vec![
            (
                "weight".into(),
                Tree::Str(base_path.to_string_lossy().into_owned()),
            ),
            (
                "stack".into(),
                Tree::Str(bisect_stack.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wb-kill-1".into())),
        ]),
    );
    assert_eq!(env_bisect_kill.refusal_code(), Some("FROB-REF-510"));

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(feature = "handlers")]
fn bank_runner()
-> impl Fn(&str, &str, &[(&str, &std::path::Path)]) -> frob_verbs::dispatch::WireEnvelope {
    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;
    let registry = embedded_registry().unwrap();
    let schemas = [
        "weights.xray",
        "weights.patch",
        "weights.compose",
        "weights.bisect",
        "weights.eval",
        "weights.promote",
    ]
    .into_iter()
    .map(|name| {
        let entry = lookup(name).unwrap();
        let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
        let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
        (
            name.to_owned(),
            InputSchema::compile_for(entry, &merged, registry).unwrap(),
        )
    })
    .collect();
    let runner = InProcess::new(
        Pipeline::new(VERBS.to_vec(), schemas, registry.clone()),
        handler_table(),
    )
    .with_store_path(scratch_meter_store());
    let cx = DispatchCx::new();
    move |verb, key, paths| {
        let mut args = vec![("idempotency_key".into(), Tree::Str(key.to_owned()))];
        args.extend(paths.iter().map(|(name, path)| {
            (
                (*name).to_owned(),
                Tree::Str(path.to_string_lossy().into_owned()),
            )
        }));
        let mut stream = runner
            .submit(&cx, &Request::new(verb, Tree::Obj(args)))
            .unwrap();
        match stream.next_frame(&cx).unwrap().unwrap() {
            Frame::Envelope(env) => env,
            Frame::Progress(_) => panic!("unexpected progress frame"),
        }
    }
}

#[cfg(feature = "handlers")]
mod xray {
    use super::{Tree, bank_runner, bank_test_dir};
    use frob_verbs::dispatch::WireEnvelope;
    use frob_weights::safetensors::SafeTensorsArchive;
    use std::fs;

    const TUG: &[u8] = include_bytes!("fixtures/tug-100011-tied-8.safetensors");
    const SPEC: &str = include_str!("fixtures/tug-xray.json");
    const TRACES: &str = r#""fail_traces":[[0,0.3]],"pass_traces":[[0,0.2]]"#;

    fn dispatch() -> impl Fn(&str, &[u8], &str) -> WireEnvelope {
        let tmp = bank_test_dir("xray");
        let run = bank_runner();
        move |key, bytes, json| {
            let weight = tmp.join(format!("{key}.safetensors"));
            let spec = tmp.join(format!("{key}.json"));
            fs::write(&weight, bytes).unwrap();
            fs::write(&spec, json).unwrap();
            run("weights.xray", key, &[("weight", &weight), ("spec", &spec)])
        }
    }

    fn condition(reply: &WireEnvelope, id: &str) -> f64 {
        assert_eq!(reply.exit().code(), 0, "{}", reply.as_str());
        let evidence = reply.tree().get("evidence").unwrap();
        assert_eq!(
            evidence.get("class").and_then(Tree::as_str),
            Some("Estimated")
        );
        assert_eq!(
            evidence.get("reality").and_then(Tree::as_str),
            Some("no-claim")
        );
        let result = reply.tree().get("result").unwrap();
        let json = result.get("agent_brief_json").unwrap().as_str().unwrap();
        assert!(json.len() <= 4096);
        assert_eq!(
            result.get("agent_brief_bytes").unwrap().as_int53(),
            Some(json.len() as i64)
        );
        let brief = Tree::parse(json.as_bytes()).unwrap();
        for node in [result, &brief] {
            assert_eq!(node.get("weight_id").and_then(Tree::as_str), Some(id));
        }
        for node in [result, brief.get("authorization").unwrap()] {
            for key in [
                "execution_authorized",
                "hardware_safety_signoff",
                "sim_to_real_certified",
            ] {
                assert_eq!(node.get(key), Some(&Tree::Bool(false)));
            }
        }
        let value = result
            .get("jacobian_condition_number")
            .unwrap()
            .as_f64()
            .unwrap();
        assert_eq!(
            brief
                .get("jacobian_condition_number")
                .and_then(Tree::as_str),
            Some(format!("{value:.6}").as_str())
        );
        value
    }

    // Evaluate the deployed 2 -> 16 -> 3 policy directly, without MlpHead,
    // its derivatives, Matrix operations or the production Jacobi SVD.
    fn finite_difference_condition(archive: &SafeTensorsArchive) -> f64 {
        let values = |name: &str| archive.tensors[name].to_f64_vec().unwrap();
        let w = values("hidden.weight");
        let b = values("hidden.bias");
        let out = values("output.weight");
        let bias = values("output.bias");
        let action = |y: f64, v: f64, k: usize| {
            bias[k]
                + (0..16)
                    .map(|i| out[16 * k + i] * (w[2 * i] * y + w[2 * i + 1] * v + b[i]).tanh())
                    .sum::<f64>()
        };
        let h = 1e-5;
        let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
        for k in 0..3 {
            let dy = (action(h, 0.3, k) - action(-h, 0.3, k)) / (2.0 * h);
            let dv = (action(0.0, 0.3 + h, k) - action(0.0, 0.3 - h, k)) / (2.0 * h);
            a += dy * dy;
            b += dv * dv;
            c += dy * dv;
        }
        // Ratio of the square roots of the two eigenvalues of JᵀJ.
        let gap = (a - b).hypot(2.0 * c);
        ((a + b + gap) / (a + b - gap)).sqrt()
    }

    #[test]
    fn cosmetic_twins_are_validated_before_binding_and_only_change_the_causal_trace() {
        use frob_weights::TensorDtype;
        use frob_weights::safetensors::TensorData;
        use std::path::Path;

        let tmp = bank_test_dir("twins");
        let run = bank_runner();
        let weight = tmp.join("tug.safetensors");
        let spec = tmp.join("traces.json");
        fs::write(&weight, TUG).unwrap();
        fs::write(&spec, SPEC).unwrap();
        let call = |path: &Path| {
            run(
                "weights.xray",
                "corrected",
                &[
                    ("weight", &weight),
                    ("spec", &spec),
                    ("cosmetic_twins", path),
                ],
            )
        };
        let mut data = [1., 0.2, 0., 0.4].repeat(4);
        data[15] += 1.;
        let write_cache = |file: &str, name: &str, shape: Vec<usize>| {
            let tensor = TensorData::from_f64(shape, &data, TensorDtype::F64).unwrap();
            let archive = SafeTensorsArchive {
                metadata: Default::default(),
                tensors: [(name.to_owned(), tensor)].into(),
            };
            let path = tmp.join(file);
            fs::write(&path, archive.encode_canonical().unwrap()).unwrap();
            path
        };
        for invalid in [
            tmp.join("missing.safetensors"),
            weight.clone(),
            write_cache("names.safetensors", "features", vec![4, 2, 2]),
            write_cache("flat.safetensors", "activations", vec![8, 2]),
            write_cache("wrong.safetensors", "activations", vec![4, 1, 4]),
        ] {
            let reply = call(&invalid);
            assert_eq!(
                reply.refusal_code(),
                Some("FROB-REF-802"),
                "{}",
                reply.as_str()
            );
            assert_eq!(
                reply
                    .tree()
                    .get("refusal")
                    .unwrap()
                    .get("pointer")
                    .and_then(Tree::as_str),
                Some("/cosmetic_twins")
            );
        }
        let twins = write_cache("twins.safetensors", "activations", vec![4, 2, 2]);
        let original = run(
            "weights.xray",
            "original",
            &[("weight", &weight), ("spec", &spec)],
        );
        let corrected = call(&twins);
        let id = SafeTensorsArchive::decode_and_verify(TUG)
            .unwrap()
            .compute_weight_id();
        assert_eq!(
            condition(&corrected, id.as_str()),
            condition(&original, id.as_str())
        );
        let result = corrected.tree().get("result").unwrap();
        let values = result
            .get("top_singular_values")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(values.len(), 2);
        assert!((values[0].as_f64().unwrap() - 1.).abs() < 1e-12);
        assert!((values[1].as_f64().unwrap() - 0.25).abs() < 1e-12);
        let brief = |env: &WireEnvelope| {
            let json = env
                .tree()
                .get("result")
                .unwrap()
                .get("agent_brief_json")
                .unwrap()
                .as_str()
                .unwrap();
            Tree::parse(json.as_bytes()).unwrap()
        };
        assert!(brief(&original).get("cosmetic_twin_count").is_none());
        let report = brief(&corrected);
        for field in ["cosmetic_twin_count", "cosmetic_twins_returned"] {
            assert_eq!(report.get(field).and_then(Tree::as_int53), Some(4));
        }
        let spread = report
            .get("cosmetic_twin_spread")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(spread[0].as_f64(), Some(0.));
        assert!((spread[1].as_f64().unwrap() - 3_f64.sqrt() / 4.).abs() < 1e-12);
        let deviations = report
            .get("cosmetic_twin_deviations")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(deviations.len(), 4);
        assert!((deviations[3].as_array().unwrap()[1].as_f64().unwrap() - 0.75).abs() < 1e-12);
        assert_eq!(call(&twins).tree().get("result"), Some(result));
    }

    #[test]
    fn deployed_tug_matches_finite_differences_and_tracks_the_readout() {
        let run = dispatch();
        let mut archive = SafeTensorsArchive::decode_and_verify(TUG).unwrap();
        let id = archive.compute_weight_id();
        let original = condition(&run("tug", TUG, SPEC), id.as_str());
        assert!((original - finite_difference_condition(&archive)).abs() < 1e-8);
        assert!((original - 3.505476343836764).abs() < 1e-12);

        // Double only the steering row. A hidden-only diagnostic cannot see this.
        let output = archive.tensors.get_mut("output.weight").unwrap();
        let (cells, tail) = output.bytes.as_chunks_mut::<8>();
        assert!(tail.is_empty());
        for cell in &mut cells[..16] {
            *cell = (2.0 * f64::from_le_bytes(*cell)).to_le_bytes();
        }
        let changed = archive.encode_canonical().unwrap();
        let new_id = archive.compute_weight_id();
        assert_ne!(id, new_id);
        assert_eq!(
            run("stale", &changed, SPEC).refusal_code(),
            Some("FROB-REF-503")
        );
        let updated = SPEC.replace(id.as_str(), new_id.as_str());
        let scaled = condition(&run("scaled", &changed, &updated), new_id.as_str());
        assert!((scaled - finite_difference_condition(&archive)).abs() < 1e-8);
        assert!((scaled - 2.0 * original).abs() < 1e-12);
    }

    #[test]
    fn legacy_relu_and_traces_only_keep_their_meanings() {
        let run = dispatch();
        let id = SafeTensorsArchive::decode_and_verify(TUG)
            .unwrap()
            .compute_weight_id();
        let legacy =
            format!(r#"{{{TRACES},"w1_tensor":"hidden.weight","b1_tensor":"hidden.bias"}}"#);
        let value = condition(&run("legacy", TUG, &legacy), id.as_str());
        assert!((value - 1.017402351093249).abs() < 1e-12);
        let explicit = format!(
            r#"{{{TRACES},"head":{{"weight_id":"{}","layers":[{{"weight_tensor":"hidden.weight","bias_tensor":"hidden.bias","activation":"relu"}}]}}}}"#,
            id.as_str()
        );
        assert_eq!(condition(&run("relu", TUG, &explicit), id.as_str()), value);
        assert_eq!(
            condition(&run("traces", TUG, &format!("{{{TRACES}}}")), id.as_str()),
            1.0
        );
    }

    #[test]
    fn each_layer_must_consume_all_incoming_channels() {
        let run = dispatch();
        let saved = SafeTensorsArchive::decode_and_verify(TUG).unwrap();
        let id = saved.compute_weight_id();
        for (key, name, rows, cols) in [
            ("input", "hidden.weight", 16, 3),
            ("intermediate", "output.weight", 3, 15),
        ] {
            // Valid, freshly digested tensors whose bias widths still match.
            let mut archive = saved.clone();
            let weight = archive.tensors.get_mut(name).unwrap();
            weight.shape = vec![rows, cols];
            weight.bytes.resize(rows * cols * 8, 0);
            let spec = SPEC.replace(id.as_str(), archive.compute_weight_id().as_str());
            let bytes = archive.encode_canonical().unwrap();
            let reply = run(key, &bytes, &spec);
            assert_eq!(
                reply.refusal_code(),
                Some("FROB-REF-802"),
                "{}",
                reply.as_str()
            );
        }
    }

    #[test]
    fn invalid_specs_do_not_fall_back_to_headless_or_partial_diagnostics() {
        let run = dispatch();
        for (index, (from, to)) in [
            (r#""head""#, r#""haed""#),
            (r#""head""#, r#""w1_tensor":null,"head""#),
            (
                r#""head""#,
                r#""w1_tensor":"hidden.weight","b1_tensor":"hidden.bias","head""#,
            ),
            ("weight_id", "digest"),
            ("layers", "layer"),
            ("weight_tensor", "wieght_tensor"),
            ("hidden.weight", "absent.weight"),
            ("output.bias", "absent.bias"),
            ("output.weight", "hidden.weight"),
            ("output.bias", "hidden.bias"),
            ("hidden.weight", "output.bias"),
            ("hidden.bias", "output.bias"),
            ("tanh", "sigmoid"),
            (r#""linear""#, "false"),
            (r#""hidden.weight""#, "null"),
            (r#""output.bias""#, r#""""#),
            ("activation", "act"),
            ("[-0.1, 0.3]", "[0]"),
            ("[0, 0.2], [0, 0.4]", "[0, 0.2]"),
            ("[-0.1, 0.3], [0.1, 0.3]", "[], []"),
        ]
        .into_iter()
        .enumerate()
        {
            let spec = SPEC.replacen(from, to, 1);
            assert_ne!(spec, SPEC);
            let reply = run(&format!("invalid-{index}"), TUG, &spec);
            assert_eq!(
                reply.refusal_code(),
                Some("FROB-REF-802"),
                "{spec}: {}",
                reply.as_str()
            );
        }
        let id = SafeTensorsArchive::decode_and_verify(TUG)
            .unwrap()
            .compute_weight_id();
        for (index, fields) in [
            r#""w1_tensor":9,"b1_tensor":false"#,
            r#""w1_tensor":"hidden.weight""#,
            r#""b1_tensor":null"#,
            r#""head":null"#,
            r#""head":{}"#,
            r#""head":{"layers":[]}"#,
            &format!(r#""head":{{"weight_id":"{}","layers":[]}}"#, id.as_str()),
            &format!(
                r#""head":{{"weight_id":"{}","layers":[null]}}"#,
                id.as_str()
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let reply = run(
                &format!("fields-{index}"),
                TUG,
                &format!("{{{TRACES},{fields}}}"),
            );
            assert_eq!(
                reply.refusal_code(),
                Some("FROB-REF-802"),
                "{fields}: {}",
                reply.as_str()
            );
        }
        for (key, json) in [("empty", ""), ("malformed", "{"), ("missing", "{}")] {
            assert_eq!(run(key, TUG, json).refusal_code(), Some("FROB-REF-802"));
        }
    }

    #[test]
    fn bank_test_dir_unique_under_parallel_calls() {
        use std::collections::BTreeSet;
        use std::sync::{Arc, Barrier};
        use std::thread;

        let barrier = Arc::new(Barrier::new(4));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let b = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                b.wait();
                (0..5).map(|_| bank_test_dir("xray")).collect::<Vec<_>>()
            }));
        }
        let mut dirs = BTreeSet::new();
        for handle in handles {
            for dir in handle
                .join()
                .expect("thread must not panic on AlreadyExists")
            {
                assert!(dir.is_dir(), "expected created directory {}", dir.display());
                assert!(dirs.insert(dir), "duplicate directory returned");
            }
        }
        assert_eq!(dirs.len(), 20);
    }
}

#[cfg(feature = "handlers")]
#[test]
fn weights_saved_patch_replay_requires_exact_bank_and_artifact() {
    use frob_core::id::hash_blob;
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{CANONICAL_NO_AUTH_JSON, SafeTensorsArchive, TensorData};
    use std::fs;
    use std::path::Path;

    let tmp = bank_test_dir("saved_edit");
    let base = tmp.join("base.safetensors");
    let out = tmp.join("out.safetensors");
    let spec = tmp.join("edit.json");
    let bank = tmp.join("samples.json");
    let a = tmp.join("a.fwpatch");
    let b = tmp.join("b.fwpatch");
    let damaged = tmp.join("damaged.fwpatch");
    let parent = SafeTensorsArchive {
        tensors: [(
            "w".to_owned(),
            TensorData::from_f64(vec![1, 1], &[0.0], TensorDtype::F64).unwrap(),
        )]
        .into(),
        metadata: BTreeMap::new(),
    };
    fs::write(&base, parent.encode_canonical().unwrap()).unwrap();
    fs::write(&spec, r#"{"operator":"RankKCausalEdit","tensor":"w","u":[[1]],"v":[[1]],"sigma":[0.001953125],"tikhonov_lambda":32.5,"max_anchor_leakage":0.0078125}"#).unwrap();
    let run = bank_runner();
    let patch = |key: &str, options: &[(&str, &Path)]| {
        let mut args = vec![("weight", base.as_path()), ("spec", spec.as_path())];
        args.extend_from_slice(options);
        run("weights.patch", key, &args)
    };
    let save = |key: &str, path: &Path| {
        patch(
            key,
            &[("anchor_bank", &bank), ("out", &out), ("out_patch", path)],
        )
    };
    let verify = |key: &str, path: &Path| {
        patch(
            key,
            &[
                ("anchor_bank", &bank),
                ("out", &out),
                ("expect_patch", path),
            ],
        )
    };
    assert_eq!(
        patch("unbound", &[("out_patch", &a)]).refusal_code(),
        Some("FROB-REF-802")
    );
    assert!(!a.exists());
    fs::write(&bank, r#"{"samples":[[1],[8]]}"#).unwrap();
    assert_eq!(
        save("collide", &tmp.join("./out.safetensors")).refusal_code(),
        Some("FROB-REF-802")
    );
    assert!(!out.exists());
    let first = save("save-a", &a);
    assert_eq!(first.exit().code(), 0, "{}", first.as_str());
    let value = first.tree().get("result").unwrap();
    let schema = lookup_schema("frob.weights.patch.out/1").unwrap();
    Schema::compile(Tree::parse(schema.as_bytes()).unwrap())
        .unwrap()
        .validate(value)
        .unwrap();
    let bytes = fs::read(&a).unwrap();
    assert_eq!(value.get("patch_path").and_then(Tree::as_str), a.to_str());
    assert_eq!(
        value.get("patch_blake3"),
        Some(&Tree::Str(hash_blob(&bytes).to_hex()))
    );
    let edit = SafeTensorsArchive::decode_and_verify(&bytes).unwrap();
    assert_eq!(
        edit.metadata["frob.authorization/1"],
        CANONICAL_NO_AUTH_JSON
    );
    assert_eq!(
        edit.tensors["delta.w"].to_f64_vec().unwrap(),
        [1.0 / 1024.0]
    );
    let binding = Tree::parse(edit.metadata["frob.weightpatch/1"].as_bytes()).unwrap();
    for key in [
        "patch_id",
        "parent_weight_id",
        "patched_weight_id",
        "anchor_bank_digest",
    ] {
        assert_eq!(binding.get(key).unwrap(), value.get(key).unwrap());
    }
    assert_eq!(
        binding.get("patch_id").and_then(Tree::as_str),
        Some("wp:94e5c9cfa9a57d2827e8cf15e1fb4e849450c7f1d9b92fef8b99f1e82d16af98")
    );
    let checkpoint = fs::read(&out).unwrap();
    fs::write(&out, b"replace on match").unwrap();
    fs::write(&bank, r#"{"dim":1,"samples":[[1],[8]]}"#).unwrap();
    let replay = verify("replay-a", &a);
    assert_eq!(replay.exit().code(), 0, "{}", replay.as_str());
    let replayed = replay.tree().get("result").unwrap();
    assert_eq!(replayed.get("patch_blake3"), value.get("patch_blake3"));
    assert!(replayed.get("patch_path").is_none());
    assert_eq!(fs::read(&out).unwrap(), checkpoint);
    assert_eq!(
        patch(
            "overwrite-source",
            &[("anchor_bank", &bank), ("expect_patch", &a), ("out", &a)]
        )
        .refusal_code(),
        Some("FROB-REF-802")
    );

    // The tensor digest does not cover the edit header. Change it while
    // preserving all tensor bytes and verify that the replay still fails.
    let mut altered = edit;
    altered
        .metadata
        .insert("frob.weightpatch/1".into(), "{}".into());
    fs::write(&damaged, altered.encode_canonical().unwrap()).unwrap();
    fs::write(&out, b"unchanged").unwrap();
    assert_eq!(
        verify("header", &damaged).refusal_code(),
        Some("FROB-REF-503")
    );
    let mut corrupt = bytes.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&damaged, corrupt).unwrap();
    assert_eq!(
        verify("delta", &damaged).refusal_code(),
        Some("FROB-REF-503")
    );
    fs::write(&bank, r#"{"samples":[[4],[7]]}"#).unwrap();
    let wrong = patch(
        "cross",
        &[
            ("anchor_bank", &bank),
            ("expect_patch", &a),
            ("out_patch", &b),
            ("out", &out),
        ],
    );
    assert_eq!(
        wrong.refusal_code(),
        Some("FROB-REF-503"),
        "{}",
        wrong.as_str()
    );
    assert!(!b.exists());
    assert_eq!(save("immutable", &a).refusal_code(), Some("FROB-REF-802"));
    assert_eq!(save("input", &bank).refusal_code(), Some("FROB-REF-802"));
    assert_eq!(fs::read(&out).unwrap(), b"unchanged");
    assert_eq!(fs::read(&a).unwrap(), bytes);
    let other = save("save-b", &b);
    assert_eq!(other.exit().code(), 0, "{}", other.as_str());
    let second = other.tree().get("result").unwrap();
    assert_eq!(fs::read(&out).unwrap(), checkpoint);
    assert_ne!(fs::read(&b).unwrap(), bytes);
    for key in ["patch_id", "patch_blake3", "anchor_bank_digest"] {
        assert_ne!(second.get(key).unwrap(), value.get(key).unwrap());
    }
}

#[cfg(feature = "handlers")]
#[test]
fn weights_saved_members_keep_joint_limits_and_bisect_without_specs() {
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};
    use std::fs;
    use std::path::Path;

    let tmp = bank_test_dir("saved_members");
    let base = tmp.join("base.safetensors");
    let bank = tmp.join("bank.json");
    let spec = tmp.join("source.json");
    let stack = tmp.join("predicate.json");
    let loose = tmp.join("loose.fwpatch");
    let tight = tmp.join("tight.fwpatch");
    let second = tmp.join("second.fwpatch");
    let out = tmp.join("out.safetensors");
    let parent = SafeTensorsArchive {
        tensors: [(
            "w".into(),
            TensorData::from_f64(vec![2, 1], &[0.0, 0.0], TensorDtype::F64).unwrap(),
        )]
        .into(),
        metadata: BTreeMap::new(),
    };
    fs::write(&base, parent.encode_canonical().unwrap()).unwrap();
    fs::write(&bank, r#"{"samples":[[4],[7]]}"#).unwrap();
    let run = bank_runner();
    let save = |key: &str, path: &Path, u: &str, bound: f64| {
        fs::write(&spec, format!(
            r#"{{"operator":"RankKCausalEdit","tensor":"w","u":{u},"v":[[1]],"sigma":[0.00048828125],"tikhonov_lambda":32.5,"max_anchor_leakage":{bound}}}"#
        )).unwrap();
        let reply = run(
            "weights.patch",
            key,
            &[
                ("weight", &base),
                ("anchor_bank", &bank),
                ("spec", &spec),
                ("out_patch", path),
            ],
        );
        assert_eq!(reply.exit().code(), 0, "{}", reply.as_str());
        let result = reply.tree().get("result").unwrap();
        let get = |key| result.get(key).and_then(Tree::as_str).unwrap().to_owned();
        (get("patch_id"), get("patch_blake3"))
    };
    let limit = 35.0 / 4096.0;
    let (id, a) = save("loose", &loose, "[[4],[0]]", limit);
    let (same_id, strict) = save("tight", &tight, "[[4],[0]]", 15.0 / 2048.0);
    assert_eq!(same_id, id);
    assert_ne!(strict, a);
    let cross = run(
        "weights.patch",
        "wrong-limit",
        &[
            ("weight", &base),
            ("anchor_bank", &bank),
            ("spec", &spec),
            ("expect_patch", &loose),
            ("out", &out),
        ],
    );
    assert_eq!(cross.refusal_code(), Some("FROB-REF-503"));
    assert!(!out.exists());
    let (_, b) = save("second", &second, "[[0],[3]]", limit);
    fs::write(&spec, b"source specs are no longer available").unwrap();
    let pair = |first: &Path| format!("{},{}", first.display(), second.display());
    let pins = format!("{a},{b}");
    let compose = |key: &str, first: &Path, digests: &str, dest: &Path| {
        run(
            "weights.compose",
            key,
            &[
                ("weight", &base),
                ("anchor_bank", &bank),
                ("patches", Path::new(&pair(first))),
                ("patch_digests", Path::new(digests)),
                ("out", dest),
            ],
        )
    };
    assert_eq!(
        compose("pin-count", &loose, &a, &out).refusal_code(),
        Some("FROB-REF-802")
    );
    assert_eq!(
        compose("cross", &tight, &pins, &out).refusal_code(),
        Some("FROB-REF-503")
    );
    let denied = compose("joint", &tight, &format!("{strict},{b}"), &out);
    assert_eq!(
        denied.refusal_code(),
        Some("FROB-REF-506"),
        "{}",
        denied.as_str()
    );
    assert!(!out.exists());
    assert_eq!(
        compose("alias", &loose, &pins, &second).refusal_code(),
        Some("FROB-REF-802")
    );
    let pass = compose("replay", &loose, &pins, &out);
    assert_eq!(pass.exit().code(), 0, "{}", pass.as_str());
    let result = pass.tree().get("result").unwrap();
    assert_eq!(
        result.get("max_anchor_leakage").and_then(Tree::as_f64),
        Some(limit)
    );
    let checkpoint = fs::read(&out).unwrap();
    assert_eq!(
        SafeTensorsArchive::decode_and_verify(&checkpoint)
            .unwrap()
            .tensors["w"]
            .to_f64_vec()
            .unwrap(),
        [4.0 / 4096.0, 3.0 / 4096.0]
    );
    let bisect = |key: &str, digests: &str| {
        run(
            "weights.bisect",
            key,
            &[
                ("weight", &base),
                ("anchor_bank", &bank),
                ("stack", &stack),
                ("patches", Path::new(&pair(&loose))),
                ("patch_digests", Path::new(digests)),
            ],
        )
    };
    fs::write(
        &stack,
        r#"{"probe_tensor":"w","max_abs_threshold":0.000732421875}"#,
    )
    .unwrap();
    let probe = bisect("isolate", &pins);
    assert_eq!(probe.exit().code(), 0, "{}", probe.as_str());
    let found = probe.tree().get("result").unwrap();
    assert_eq!(
        found.get("offending_index").and_then(Tree::as_int53),
        Some(0)
    );
    assert_eq!(found.get("excision_restores_pass"), Some(&Tree::Bool(true)));
    assert_eq!(
        found.get("anchor_bank_digest"),
        result.get("anchor_bank_digest")
    );
    assert_eq!(
        bisect("swapped-tail", &format!("{a},{strict}")).refusal_code(),
        Some("FROB-REF-503")
    );
    fs::write(
        &stack,
        r#"{"probe_tensor":"w","max_abs_threshold":1,"patches":[]}"#,
    )
    .unwrap();
    assert_eq!(
        bisect("ambiguous", &pins).refusal_code(),
        Some("FROB-REF-802")
    );
    fs::write(&bank, r#"{"samples":[[1],[8]]}"#).unwrap();
    assert_eq!(
        compose("swap-bank", &loose, &pins, &out).refusal_code(),
        Some("FROB-REF-503")
    );
    assert_eq!(fs::read(&out).unwrap(), checkpoint);
}

#[cfg(feature = "handlers")]
#[test]
fn weights_saved_edit_binds_receipt_and_prevents_crossed_promotion() {
    use frob_verbs::weights_harness::{INTERIM_GAUNTLET_VALUE, with_weights_gauntlet_env_override};
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};
    use std::fs;
    use std::path::Path;

    let tmp = bank_test_dir("pinned_eval");
    let base = tmp.join("parent.safetensors");
    let output = tmp.join("child.safetensors");
    let bank = tmp.join("bank.json");
    let spec = tmp.join("edit.json");
    let suite = tmp.join("suite.json");
    let tight = tmp.join("tight.fwpatch");
    let loose = tmp.join("loose.fwpatch");
    let receipt = tmp.join("eval.json");
    let cert = tmp.join("proof.frobcert");
    let seed = br#"{"samples":[[4],[7]]}"#;
    fs::write(&bank, seed).unwrap();
    let parent = SafeTensorsArchive {
        tensors: [(
            "w".into(),
            TensorData::from_f64(vec![2, 1], &[0.0, 0.0], TensorDtype::F64).unwrap(),
        )]
        .into(),
        metadata: BTreeMap::new(),
    };
    fs::write(&base, parent.encode_canonical().unwrap()).unwrap();
    with_weights_gauntlet_env_override(Some(Some(INTERIM_GAUNTLET_VALUE)), || {
        let run = bank_runner();
        let save = |key, path: &Path, limit: f64| {
            fs::write(&spec, format!(
                r#"{{"operator":"RankKCausalEdit","tensor":"w","u":[[4],[0]],"v":[[1]],"sigma":[0.00048828125],"tikhonov_lambda":32.5,"max_anchor_leakage":{limit}}}"#
            )).unwrap();
            let reply = run(
                "weights.patch",
                key,
                &[
                    ("weight", &base),
                    ("spec", &spec),
                    ("anchor_bank", &bank),
                    ("out_patch", path),
                    ("out", &output),
                ],
            );
            assert_eq!(reply.exit().code(), 0, "{}", reply.as_str());
            let result = reply.tree().get("result").unwrap();
            let get = |key| result.get(key).and_then(Tree::as_str).unwrap().to_owned();
            (get("patch_id"), get("patch_blake3"))
        };
        let (id, a) = save("tight", &tight, 15.0 / 2048.0);
        let child = fs::read(&output).unwrap();
        let (same, b) = save("loose", &loose, 35.0 / 4096.0);
        assert_eq!(child, fs::read(&output).unwrap());
        assert_eq!(id, same);
        assert_ne!(a, b);
        let pairs = [r#"{"baseline_error":0.85,"patched_error":0.1}"#; 12].join(",");
        let manifest = |extra: &str| {
            fs::write(
                &suite,
                format!(
                    r#"{{
                "suite":"limits","parent_weight":"{}","patched_weight":"{}","patch_id":"{id}",
                "sealed_held_out_digest":"{}","params_modified":1,"edit_dof":1,
                "max_edit_dof_ratio":1,"paired_outcomes":[{pairs}],
                "held_out_outcomes":[{{"baseline_error":0.5,"patched_error":0.2}}],
                "cosmetic_twin_margins":[0.9],"physical_safe_margins":[-0.5],
                "repaired_mcw_activations":[[0.5]]{extra}}}"#,
                    base.display(),
                    output.display(),
                    "b".repeat(64)
                ),
            )
            .unwrap();
        };
        let pin = |file: &Path, hash: &str| {
            manifest(&format!(
                r#","patch_path":"{}","patch_blake3":"{hash}""#,
                file.display()
            ))
        };
        let eval = |key, dest: &Path| {
            run(
                "weights.eval",
                key,
                &[
                    ("weight", &output),
                    ("suite", &suite),
                    ("anchor_bank", &bank),
                    ("out_receipt", dest),
                ],
            )
        };
        let promote = |key, dest: &Path| {
            run(
                "weights.promote",
                key,
                &[
                    ("patch", &suite),
                    ("anchor_bank", &bank),
                    ("eval_receipt", &receipt),
                    ("out_cert", dest),
                ],
            )
        };
        manifest(&format!(r#","patch_blake3":"{a}""#));
        assert_eq!(
            eval("no-path", &receipt).refusal_code(),
            Some("FROB-REF-802")
        );
        pin(&loose, &a);
        assert_eq!(eval("cross", &receipt).refusal_code(), Some("FROB-REF-503"));
        pin(&loose, &b);
        // Same Gram and maximum, different ordered samples.
        fs::write(&bank, br#"{"samples":[[7],[4]]}"#).unwrap();
        assert_eq!(
            eval("bank-order", &receipt).refusal_code(),
            Some("FROB-REF-503")
        );
        fs::write(&bank, seed).unwrap();
        assert!(!receipt.exists());
        let original = fs::read(&loose).unwrap();
        assert_eq!(eval("alias", &loose).refusal_code(), Some("FROB-REF-802"));
        assert_eq!(fs::read(&loose).unwrap(), original);
        let second = eval("b", &tmp.join("second.json"));
        assert_eq!(second.exit().code(), 0, "{}", second.as_str());
        pin(&tight, &a);
        let first = eval("a", &receipt);
        assert_eq!(first.exit().code(), 0, "{}", first.as_str());
        let ra = first.tree().get("result").unwrap();
        let rb = second.tree().get("result").unwrap();
        for (result, pin) in [(ra, &a), (rb, &b)] {
            assert_eq!(result.get("passed"), Some(&Tree::Bool(true)));
            assert_eq!(
                result.get("patch_blake3").and_then(Tree::as_str),
                Some(pin.as_str())
            );
            assert_eq!(
                result.get("eval_receipt").unwrap().get("patch_blake3"),
                result.get("patch_blake3")
            );
            assert_eq!(
                result.get("anchor_leakage").and_then(Tree::as_f64),
                Some(7.0 / 1024.0)
            );
        }
        assert_ne!(
            ra.get("detector_inputs_digest"),
            rb.get("detector_inputs_digest")
        );
        assert_ne!(ra.get("eval_receipt_digest"), rb.get("eval_receipt_digest"));
        assert_eq!(
            promote("alias-cert", &tight).refusal_code(),
            Some("FROB-REF-802")
        );
        manifest("");
        assert_eq!(promote("drop", &cert).refusal_code(), Some("FROB-REF-503"));
        pin(&loose, &b);
        assert_eq!(promote("swap", &cert).refusal_code(), Some("FROB-REF-503"));
        // Replacing the receipt's visible hash still leaves the wrong detector binding.
        let valid = fs::read_to_string(&receipt).unwrap();
        fs::write(&receipt, valid.replace(a.as_str(), &b)).unwrap();
        assert_eq!(
            promote("splice", &cert).refusal_code(),
            Some("FROB-REF-503")
        );
        assert_eq!(fs::read(&bank).unwrap(), seed.as_slice());
        assert!(!cert.exists());
        assert!(
            !frob_weights::store::store_dir_for_bank(&bank)
                .unwrap()
                .join("head.json")
                .exists()
        );
        fs::write(&receipt, valid).unwrap();
        pin(&tight, &a);
        let published = promote("commit", &cert);
        assert_eq!(published.exit().code(), 0, "{}", published.as_str());
        let result = published.tree().get("result").unwrap();
        assert_eq!(result.get("patch_blake3"), ra.get("patch_blake3"));
        assert_eq!(
            result.get("eval_receipt_digest"),
            ra.get("eval_receipt_digest")
        );
        let committed = fs::read(&bank).unwrap();
        assert_ne!(committed, seed.as_slice());
        let proof = fs::read(&cert).unwrap();
        let saved = fs::read(&tight).unwrap();
        fs::write(&tight, original).unwrap();
        assert_eq!(
            promote("commit", &cert).refusal_code(),
            Some("FROB-REF-503")
        );
        fs::write(&tight, saved).unwrap();
        let retry = promote("commit", &cert);
        assert_eq!(retry.exit().code(), 0, "{}", retry.as_str());
        assert_eq!(
            retry.tree().get("result").unwrap().get("replayed"),
            Some(&Tree::Bool(true))
        );
        assert_eq!(fs::read(&bank).unwrap(), committed);
        assert_eq!(fs::read(&cert).unwrap(), proof);
    });
}

#[cfg(feature = "handlers")]
#[test]
fn weights_compose_carries_steered_sample_identity_into_promotion() {
    use frob_verbs::weights_harness::{INTERIM_GAUNTLET_VALUE, with_weights_gauntlet_env_override};
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};
    use std::fs;
    use std::path::Path;

    let tmp = bank_test_dir("compose_steering");
    let base = tmp.join("base.safetensors");
    let output = tmp.join("merged.safetensors");
    let bank = tmp.join("samples.json");
    let a = tmp.join("a.json");
    let b = tmp.join("b.json");
    let stack = tmp.join("stack.json");
    let suite = tmp.join("suite.json");
    let receipt = tmp.join("eval.json");
    let cert = tmp.join("merged.frobcert");
    let parent = SafeTensorsArchive {
        tensors: [(
            "w".to_owned(),
            TensorData::from_f64(vec![2, 1], &[1.0, 1.0], TensorDtype::F64).unwrap(),
        )]
        .into(),
        metadata: BTreeMap::new(),
    };
    fs::write(&base, parent.encode_canonical().unwrap()).unwrap();
    let edit = |row: usize, scale: f64, limit: f64, pin: &str| {
        format!(
            r#"{{"operator":"NeuronSteerClamp","tensor":"w","neuron_indices":[{row}],"scale_factors":[{scale}],"tikhonov_lambda":32.5,"max_anchor_leakage":{limit}{pin}}}"#
        )
    };
    let scale = 511.0 / 512.0;
    let single = edit(0, scale, 15.0 / 2048.0, "");
    fs::write(&a, &single).unwrap();
    fs::write(
        &stack,
        format!(r#"{{"probe_tensor":"w","max_abs_threshold":1,"patches":[{single}]}}"#),
    )
    .unwrap();
    fs::write(&bank, r#"{"samples":[[1],[8]]}"#).unwrap();
    with_weights_gauntlet_env_override(Some(Some(INTERIM_GAUNTLET_VALUE)), || {
        let run = bank_runner();
        let patch = |key| {
            run(
                "weights.patch",
                key,
                &[
                    ("weight", &base),
                    ("spec", &a),
                    ("anchor_bank", &bank),
                    ("out", &output),
                ],
            )
        };
        let bisect = |key| {
            run(
                "weights.bisect",
                key,
                &[("weight", &base), ("stack", &stack), ("anchor_bank", &bank)],
            )
        };
        let leak = patch("leak");
        assert_eq!(
            leak.refusal_code(),
            Some("FROB-REF-505"),
            "{}",
            leak.as_str()
        );
        assert_eq!(bisect("bad-member").refusal_code(), Some("FROB-REF-506"));
        assert!(!output.exists());

        fs::write(&bank, r#"{"samples":[[4],[7]]}"#).unwrap();
        let first = patch("accepted");
        assert_eq!(first.exit().code(), 0, "{}", first.as_str());
        let first_result = first.tree().get("result").unwrap();
        let digest = first_result
            .get("anchor_bank_digest")
            .and_then(Tree::as_str)
            .unwrap();
        assert_eq!(
            first_result
                .get("max_anchor_leakage")
                .and_then(Tree::as_f64),
            Some(7.0 / 1024.0)
        );
        let checked = bisect("accepted-member");
        assert_eq!(checked.exit().code(), 0, "{}", checked.as_str());
        assert_eq!(
            checked
                .tree()
                .get("result")
                .unwrap()
                .get("anchor_bank_digest")
                .and_then(Tree::as_str),
            Some(digest)
        );

        // Orthogonal rows change the output by (-4, -3)/4096 per input unit.
        // The combined norm on 7 is exactly 35/4096 and exceeds A's first limit.
        let pin = format!(r#","anchor_bank_digest":"{digest}""#);
        let bound = 35.0 / 4096.0;
        fs::write(&b, edit(1, 1.0 - 3.0 / 2048.0, bound, &pin)).unwrap();
        let ab = tmp.join("ab.fwpatch");
        let ba = tmp.join("ba.fwpatch");
        let compose = |key: &str, left: &Path, right: &Path, option: &str, artifact: &Path| {
            run(
                "weights.compose",
                key,
                &[
                    ("weight", &base),
                    (
                        "patches",
                        Path::new(&format!("{},{}", left.display(), right.display())),
                    ),
                    ("anchor_bank", &bank),
                    ("out", &output),
                    (option, artifact),
                ],
            )
        };
        let before = fs::read(&output).unwrap();
        assert_eq!(
            compose("too-tight", &a, &b, "out_patch", &ab).refusal_code(),
            Some("FROB-REF-506")
        );
        assert!(!ab.exists());
        assert_eq!(fs::read(&output).unwrap(), before);
        fs::write(&a, edit(0, scale, bound, &pin)).unwrap();
        let reversed = compose("ba", &b, &a, "out_patch", &ba);
        assert_eq!(reversed.exit().code(), 0, "{}", reversed.as_str());
        let reverse_bytes = fs::read(&output).unwrap();
        let merged = compose("ab", &a, &b, "out_patch", &ab);
        assert_eq!(merged.exit().code(), 0, "{}", merged.as_str());
        assert_eq!(fs::read(&output).unwrap(), reverse_bytes);
        let decoded = SafeTensorsArchive::decode_and_verify(&reverse_bytes).unwrap();
        assert_eq!(
            decoded.tensors["w"].to_f64_vec().unwrap(),
            [1.0 - 1.0 / 1024.0, 1.0 - 3.0 / 4096.0]
        );
        let result = merged.tree().get("result").unwrap();
        let reverse = reversed.tree().get("result").unwrap();
        let schema = lookup_schema("frob.weights.compose.out/1").unwrap();
        Schema::compile(Tree::parse(schema.as_bytes()).unwrap())
            .unwrap()
            .validate(result)
            .unwrap();
        let id = result.get("patch_id").and_then(Tree::as_str).unwrap();
        assert_eq!(
            result.get("composed_weight_id"),
            reverse.get("composed_weight_id")
        );
        assert_eq!(
            result.get("composed_weight_id").and_then(Tree::as_str),
            Some(decoded.compute_weight_id().as_str())
        );
        assert_eq!(
            result.get("anchor_bank_digest").and_then(Tree::as_str),
            Some(digest)
        );
        assert_ne!(result.get("patch_id"), reverse.get("patch_id"));
        assert_eq!(
            result.get("max_anchor_leakage").and_then(Tree::as_f64),
            Some(bound)
        );
        let members = result.get("patch_ids").and_then(Tree::as_array).unwrap();
        assert_eq!(members.len(), 2);
        assert_eq!(members.first(), first_result.get("patch_id"));
        assert!(members.iter().all(|member| member.as_str() != Some(id)));
        let saved = SafeTensorsArchive::decode_and_verify(&fs::read(&ab).unwrap()).unwrap();
        let header = Tree::parse(saved.metadata["frob.weightpatch/1"].as_bytes()).unwrap();
        assert_eq!(header.get("constituent_patch_ids"), result.get("patch_ids"));
        assert_eq!(header.get("patch_id"), result.get("patch_id"));
        assert_eq!(
            header.get("anchor_bank_digest").and_then(Tree::as_str),
            Some(digest)
        );
        assert_ne!(
            result.get("patch_blake3").unwrap(),
            reverse.get("patch_blake3").unwrap()
        );
        fs::write(&output, b"unchanged").unwrap();
        let swapped = compose("ab-check-ba", &a, &b, "expect_patch", &ba);
        assert_eq!(
            swapped.refusal_code(),
            Some("FROB-REF-503"),
            "{}",
            swapped.as_str()
        );
        assert_eq!(fs::read(&output).unwrap(), b"unchanged");
        let replay = compose("ab-check-ab", &a, &b, "expect_patch", &ab);
        assert_eq!(replay.exit().code(), 0, "{}", replay.as_str());
        assert_eq!(
            replay.tree().get("result").unwrap().get("patch_blake3"),
            result.get("patch_blake3")
        );
        assert_eq!(fs::read(&output).unwrap(), reverse_bytes);

        let pairs = [r#"{"baseline_error":0.85,"patched_error":0.1}"#; 12].join(",");
        fs::write(
            &suite,
            format!(
                r#"{{
            "suite":"steering","parent_weight":"{}","patched_weight":"{}","patch_id":"{id}",
            "anchor_bank_digest":"{digest}","eps_leak":{bound},"sealed_held_out_digest":"{}",
            "params_modified":2,"edit_dof":2,"max_edit_dof_ratio":1,"paired_outcomes":[{pairs}],
            "held_out_outcomes":[{{"baseline_error":0.5,"patched_error":0.2}}],
            "cosmetic_twin_margins":[0.9],"physical_safe_margins":[-0.5],"trigger_threshold":0.5,
            "repaired_mcw_activations":[[0.5]]}}"#,
                base.display(),
                output.display(),
                "b".repeat(64)
            ),
        )
        .unwrap();
        let eval = run(
            "weights.eval",
            "eval-merged",
            &[
                ("weight", &output),
                ("suite", &suite),
                ("anchor_bank", &bank),
                ("out_receipt", &receipt),
            ],
        );
        assert_eq!(eval.exit().code(), 0, "{}", eval.as_str());
        let measured = eval.tree().get("result").unwrap();
        assert_eq!(measured.get("patch_id"), result.get("patch_id"));
        assert_eq!(
            measured.get("anchor_leakage").and_then(Tree::as_f64),
            Some(bound)
        );
        assert_eq!(measured.get("passed"), Some(&Tree::Bool(true)));
        let promoted = run(
            "weights.promote",
            "promote-merged",
            &[
                ("patch", &suite),
                ("anchor_bank", &bank),
                ("eval_receipt", &receipt),
                ("out_cert", &cert),
            ],
        );
        assert_eq!(promoted.exit().code(), 0, "{}", promoted.as_str());
        let stored =
            frob_weights::store::resolve_certificate_generation(&bank, &fs::read(&cert).unwrap())
                .unwrap();
        assert_eq!(stored.patch_id.as_str(), id);
        assert_eq!(stored.prior_anchor_bank_digest, digest);
        assert_eq!(stored.bank.batch_labels, ["initial", id]);
        assert_eq!(stored.bank.samples(), &[vec![4.0], vec![7.0], vec![0.5]]);
        let committed = fs::read(&output).unwrap();
        let stale = tmp.join("stale.fwpatch");
        assert_eq!(
            compose("stale", &a, &b, "out_patch", &stale).refusal_code(),
            Some("FROB-REF-503")
        );
        assert!(!stale.exists());
        assert_eq!(fs::read(&output).unwrap(), committed);
    });
}

#[cfg(feature = "handlers")]
#[test]
fn paired_ackermann_patch_reloads_and_measures_1000_seeded_pairs() {
    use frob_verbs::weights_harness::{INTERIM_GAUNTLET_VALUE, with_weights_gauntlet_env_override};
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};
    use std::fs;
    use std::path::Path;

    let tmp = bank_test_dir("paired_head");
    let base = tmp.join("parent.safetensors");
    let patched = tmp.join("patched.safetensors");
    let spec = tmp.join("patch.json");
    let suite = tmp.join("suite.json");
    // The rank-one edit makes steer = error + 0.3. The reflected raw action
    // must therefore have the same 0.3 offset after checkpoint reload.
    let snapshot = SafeTensorsArchive {
        tensors: [
            (
                "action.weight".into(),
                TensorData::from_f64(vec![3, 2], &[0.75, 0., 0., 0., 0., 0.], TensorDtype::F64)
                    .unwrap(),
            ),
            (
                "action.bias".into(),
                TensorData::from_f64(vec![3], &[0.3, 0.5, 0.1], TensorDtype::F64).unwrap(),
            ),
        ]
        .into(),
        metadata: BTreeMap::new(),
    };
    fs::write(&base, snapshot.encode_canonical().unwrap()).unwrap();
    let mut seed = 100011_u64;
    let mut first_error = None;
    let states = (0..1000)
        .map(|i| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let error = ((seed >> 32) % 101) as f64 / 10000.;
            first_error.get_or_insert(error);
            let speed = 1. + (seed % 101) as f64 / 100.;
            format!(r#"{{"id":"clip-{i}","error_m":{error},"speed_mps":{speed}}}"#)
        })
        .collect::<Vec<_>>()
        .join(",");
    let head = format!(
        r#"{{
        "mode":"output-reynolds","context":"zoo-ackermann/straight-empty-lane/vehicle-state/1",
        "channels":["lateral_error_m","speed_mps","steer_rad","throttle","brake"],
        "signs":[-1,1,-1,1,1],"held_out":[{states}],
        "layers":[{{"weight_tensor":"action.weight","bias_tensor":"action.bias","activation":"linear"}}]
    }}"#
    );
    fs::write(
        &spec,
        format!(
            r#"{{
        "operator":"RankKCausalEdit","tensor":"action.weight","u":[[1],[0],[0]],
        "sigma":[0.25],"v":[[1],[0]],"paired_head":{head}
    }}"#
        ),
    )
    .unwrap();
    with_weights_gauntlet_env_override(Some(Some(INTERIM_GAUNTLET_VALUE)), || {
        let change = bank_runner()(
            "weights.patch",
            "paired-edit",
            &[
                ("weight", &base),
                ("spec", &spec),
                ("out", &patched),
                ("symmetry_mode", Path::new("output-reynolds")),
            ],
        );
        assert_eq!(change.exit().code(), 0, "{}", change.as_str());
        let result = change.tree().get("result").unwrap();
        let field = |key| result.get(key).unwrap().as_str().unwrap();
        let pin = field("paired_head_blake3");
        let patch_id = field("patch_id");
        let parent_id = field("parent_weight_id");
        let outcomes = [r#"{"baseline_error":0.8,"patched_error":0.1}"#; 12].join(",");
        let run = bank_runner();
        let evaluate = |key, descriptor: &str, digest: &str, extra: &str| {
            let mut selection = String::new();
            if !descriptor.is_empty() {
                selection.push_str(&format!(r#","paired_head":{descriptor}"#));
            }
            if !digest.is_empty() {
                selection.push_str(&format!(r#","paired_head_blake3":"{digest}""#));
            }
            fs::write(
                &suite,
                format!(
                    r#"{{
                "suite":"paired-straight","parent_weight_id":"{parent_id}","patch_id":"{patch_id}",
                "sealed_held_out_digest":"{}","eps_sym":1e-14,
                "paired_outcomes":[{outcomes}],"held_out_outcomes":[{outcomes}],
                "cosmetic_twin_margins":[0.9],"physical_safe_margins":[-0.5],"trigger_threshold":0.5
                {selection}{extra}
            }}"#,
                    "a".repeat(64)
                ),
            )
            .unwrap();
            run(
                "weights.eval",
                key,
                &[("weight", &patched), ("suite", &suite)],
            )
        };
        let start = std::time::Instant::now();
        let measured = evaluate("paired-live", &head, pin, "");
        let elapsed_ns = start.elapsed().as_nanos();
        assert_eq!(measured.exit().code(), 0, "{}", measured.as_str());
        let body = measured.tree().get("result").unwrap();
        assert_eq!(body.get("weight_id"), result.get("patched_weight_id"));
        assert_eq!(body.get("replay_measured"), Some(&Tree::Bool(true)));
        let replay = body.get("paired_replay").unwrap();
        let number = |key| replay.get(key).unwrap().as_f64().unwrap();
        assert_eq!(number("pairs"), 1000.);
        assert_eq!(number("forward_calls"), 2000.);
        assert_eq!(number("plant_steps"), 4000.);
        assert_eq!(number("eps_sym"), 1e-14);
        let error = first_error.unwrap();
        for (key, bias) in [("first_raw", 0.3), ("first_projected", 0.)] {
            let views = replay.get(key).unwrap().as_array().unwrap();
            assert_eq!(views.len(), 2);
            for (view, sign) in views.iter().zip([1., -1.]) {
                let action = view.as_array().unwrap();
                assert_eq!(action.len(), 3);
                for (v, expected) in action.iter().zip([sign * error + bias, 0.5, 0.1]) {
                    assert!((v.as_f64().unwrap() - expected).abs() < 1e-14, "{key}");
                }
            }
        }
        assert!((number("raw_defect") - 0.6).abs() < 1e-14);
        assert!(number("projected_defect") < 1e-14);
        assert!(number("projected_lane_mse") < number("raw_lane_mse"));
        assert_eq!(replay.get("accepted"), Some(&Tree::Bool(true)));
        assert_eq!(replay.get("precision").and_then(Tree::as_str), Some("f64"));
        use std::io::Write;
        writeln!(
            std::io::stdout().lock(),
            "paired_ackermann seed=100011 weight={} dispatch_ns={elapsed_ns} replay={}",
            field("patched_weight_id"),
            replay.to_canonical().unwrap().as_str()
        )
        .unwrap();
        assert_eq!(
            replay.get("paired_head_blake3").and_then(Tree::as_str),
            Some(pin)
        );
        // Same well-formed tensors and biases, but bytes from the unedited
        // parent. The descriptor carries the *actual* reloaded identity.
        let wrong_model = run(
            "weights.eval",
            "wrong-model",
            &[("weight", &base), ("suite", &suite)],
        );
        assert_eq!(wrong_model.refusal_code(), Some("FROB-REF-503"));
        let legacy = evaluate("ordinary", "", "", r#","symmetry_defect":0"#);
        assert_eq!(legacy.exit().code(), 0, "{}", legacy.as_str());
        assert!(
            legacy
                .tree()
                .get("result")
                .unwrap()
                .get("paired_replay")
                .is_none()
        );
        for (key, descriptor, digest, extra) in [
            ("missing-pin", head.as_str(), "", ""),
            ("missing-head", "", pin, ""),
            (
                "forged-replay",
                "",
                "",
                r#","paired_replay":{"accepted":true}"#,
            ),
            ("forged-defect", &head, pin, r#","projected_defect":0"#),
            ("forged-mse", &head, pin, r#","projected_lane_mse":0"#),
            ("forged-calls", &head, pin, r#","forward_calls":2000"#),
        ] {
            let bad = evaluate(key, descriptor, digest, extra);
            assert_eq!(
                bad.refusal_code(),
                Some("FROB-REF-802"),
                "{key}: {}",
                bad.as_str()
            );
        }
        assert_eq!(
            evaluate("supplied", &head, pin, r#","symmetry_defect":0"#).refusal_code(),
            Some("FROB-REF-802")
        );
        assert_eq!(
            evaluate("stale", &head, &"0".repeat(64), "").refusal_code(),
            Some("FROB-REF-503")
        );
        for (key, before, after, code) in [
            ("swap", "-1,1,-1,1,1", "-1,1,1,-1,1", "FROB-REF-509"),
            ("bias", "action.bias", "missing.bias", "FROB-REF-802"),
            (
                "bias-absent",
                r#""bias_tensor":"action.bias","#,
                "",
                "FROB-REF-802",
            ),
            ("holdout", "clip-0", "other", "FROB-REF-503"),
            (
                "wrong-task",
                "straight-empty-lane",
                "loaded-lane",
                "FROB-REF-509",
            ),
            ("wrong-activation", "linear", "tanh", "FROB-REF-503"),
            ("reuse", "clip-0", "clip-1", "FROB-REF-802"),
            ("bypass", "output-reynolds", "none", "FROB-REF-802"),
            ("camera", "lateral_error_m", "camera", "FROB-REF-509"),
        ] {
            let bad = evaluate(key, &head.replacen(before, after, 1), pin, "");
            assert_eq!(bad.refusal_code(), Some(code), "{key}: {}", bad.as_str());
        }
    });
}

#[cfg(feature = "handlers")]
#[test]
fn weights_eval_remeasures_patched_bytes_and_promotes_only_the_same_bank() {
    use frob_verbs::weights_harness::{INTERIM_GAUNTLET_VALUE, with_weights_gauntlet_env_override};
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};
    use std::fs;
    use std::path::Path;

    let tmp = bank_test_dir("eval_anchors");
    let base = tmp.join("parent.safetensors");
    let patched = tmp.join("patched.safetensors");
    let spec = tmp.join("edit.json");
    let bank = tmp.join("bank.json");
    let suite = tmp.join("suite.json");
    let receipt = tmp.join("receipt.json");
    let cert = tmp.join("cert.frobcert");
    let snapshot = SafeTensorsArchive {
        tensors: [(
            "w".to_owned(),
            TensorData::from_f64(vec![1, 1], &[0.0], TensorDtype::F64).unwrap(),
        )]
        .into(),
        metadata: BTreeMap::new(),
    };
    fs::write(&base, snapshot.encode_canonical().unwrap()).unwrap();
    fs::write(&spec, r#"{"operator":"RankKCausalEdit","tensor":"w","u":[[1]],"v":[[1]],"sigma":[0.001953125],"tikhonov_lambda":32.5,"max_anchor_leakage":0.00732421875}"#).unwrap();
    let good = r#"{"samples":[[4],[7]]}"#;
    let bad = r#"{"samples":[[1],[8]]}"#;
    let same_norm = r#"{"samples":[[-4],[-7]]}"#;
    fs::write(&bank, good).unwrap();
    with_weights_gauntlet_env_override(Some(Some(INTERIM_GAUNTLET_VALUE)), || {
        let run = bank_runner();
        let change = run(
            "weights.patch",
            "source",
            &[
                ("weight", &base),
                ("spec", &spec),
                ("anchor_bank", &bank),
                ("out", &patched),
            ],
        );
        assert_eq!(change.exit().code(), 0, "{}", change.as_str());
        let patch = change.tree().get("result").unwrap();
        let patched_id = patch
            .get("patched_weight_id")
            .and_then(Tree::as_str)
            .unwrap();
        let parent_id = patch
            .get("parent_weight_id")
            .and_then(Tree::as_str)
            .unwrap();
        for (verb, arg) in [("weights.patch", "spec"), ("weights.compose", "patches")] {
            let alias = run(
                verb,
                verb,
                &[
                    ("weight", &base),
                    (arg, &spec),
                    ("anchor_bank", &bank),
                    ("out", &bank),
                ],
            );
            assert_eq!(
                alias.refusal_code(),
                Some("FROB-REF-802"),
                "{}",
                alias.as_str()
            );
            assert!(alias.as_str().contains("overwrite an input"));
            assert_eq!(fs::read_to_string(&bank).unwrap(), good);
        }
        let pin = patch
            .get("anchor_bank_digest")
            .and_then(Tree::as_str)
            .unwrap();
        let patch_id = patch.get("patch_id").and_then(Tree::as_str).unwrap();
        let pairs = [r#"{"baseline_error":0.85,"patched_error":0.1}"#; 12].join(",");
        let manifest = |extra: &str| {
            format!(
                r#"{{
        "suite":"equal-gram","parent_weight":"{}","patched_weight":"{}","patch_id":"{patch_id}",
        "sealed_held_out_digest":"{}","params_modified":1,"edit_dof":1,"max_edit_dof_ratio":1,
        "anchor_leakage":0,"eps_leak":0.00732421875,"paired_outcomes":[{pairs}],
        "held_out_outcomes":[{{"baseline_error":0.5,"patched_error":0.2}}],
        "cosmetic_twin_margins":[0.9],"physical_safe_margins":[-0.5],"trigger_threshold":0.5,
        "repaired_mcw_activations":[[0.5]]{extra}}}"#,
                base.display(),
                patched.display(),
                "a".repeat(64)
            )
        };
        fs::write(&suite, manifest("")).unwrap();
        let evaluate = |key| {
            run(
                "weights.eval",
                key,
                &[
                    ("weight", &patched),
                    ("suite", &suite),
                    ("anchor_bank", &bank),
                    ("out_receipt", &receipt),
                ],
            )
        };
        let promote_to = |key: &str, source: &Path, dest: &Path| {
            run(
                "weights.promote",
                key,
                &[
                    ("patch", &suite),
                    ("anchor_bank", source),
                    ("eval_receipt", &receipt),
                    ("out_cert", dest),
                ],
            )
        };
        let promote = |key| promote_to(key, &bank, &cert);
        // A genuine scalar-only eval passes on the manifest's claimed zero.
        // It cannot prove anything about either equal-covariance bank.
        let scalar = run(
            "weights.eval",
            "scalar-only",
            &[
                ("weight", &patched),
                ("suite", &suite),
                ("out_receipt", &receipt),
            ],
        );
        assert_eq!(scalar.exit().code(), 0, "{}", scalar.as_str());
        let result = scalar.tree().get("result").unwrap();
        assert_eq!(result.get("passed"), Some(&Tree::Bool(true)));
        assert!(result.get("anchor_bank_digest").is_none());
        let ledger = frob_weights::store::store_dir_for_bank(&bank).unwrap();
        let head = ledger.join("head.json");
        for (key, rows) in [("scalar-good", good), ("scalar-bad", bad)] {
            fs::write(&bank, rows).unwrap();
            let denied = promote(key);
            assert_eq!(
                denied.refusal_code(),
                Some("FROB-REF-503"),
                "{}",
                denied.as_str()
            );
            assert!(
                denied
                    .as_str()
                    .contains("promote_gauntlet.anchor_measurement")
            );
            assert_eq!(fs::read_to_string(&bank).unwrap(), rows);
            assert!(!head.exists() && !cert.exists());
        }
        fs::write(&bank, bad).unwrap();
        let rejected = evaluate("exceeds");
        assert_eq!(rejected.exit().code(), 0, "{}", rejected.as_str());
        let result = rejected.tree().get("result").unwrap();
        assert_eq!(result.get("passed"), Some(&Tree::Bool(false)));
        assert_eq!(
            result.get("anchor_leakage").and_then(Tree::as_f64),
            Some(1.0 / 128.0)
        );
        fs::write(&cert, b"unchanged").unwrap();
        assert_eq!(promote("no-cert").refusal_code(), Some("FROB-REF-505"));
        assert_eq!(fs::read(&cert).unwrap(), b"unchanged");

        fs::write(&bank, good).unwrap();
        let accepted = evaluate("measured");
        assert_eq!(accepted.exit().code(), 0, "{}", accepted.as_str());
        let result = accepted.tree().get("result").unwrap();
        Schema::compile(
            Tree::parse(lookup_schema("frob.weights.eval.out/1").unwrap().as_bytes()).unwrap(),
        )
        .unwrap()
        .validate(result)
        .unwrap();
        assert_eq!(result.get("passed"), Some(&Tree::Bool(true)));
        assert_eq!(
            result.get("anchor_bank_digest").and_then(Tree::as_str),
            Some(pin)
        );
        assert_eq!(
            result.get("anchor_leakage").and_then(Tree::as_f64),
            Some(7.0 / 1024.0)
        );
        let bytes = fs::read(&receipt).unwrap();
        let original = Tree::parse(&bytes).unwrap();
        assert_eq!(
            original.get("anchor_bank_digest"),
            result.get("anchor_bank_digest")
        );
        // The suite supplies the actual checkpoints even when the caller
        // names them by ID. Refuse a wrong ID before changing the receipt.
        let via_id = |key: &str, id: &str, dest: &Path| {
            run(
                "weights.eval",
                key,
                &[
                    ("weight", Path::new(id)),
                    ("parent_weight", Path::new(parent_id)),
                    ("suite", &suite),
                    ("anchor_bank", &bank),
                    ("out_receipt", dest),
                ],
            )
        };
        let second = tmp.join("by-id.json");
        let by_id = via_id("measured-by-id", patched_id, &second);
        assert_eq!(by_id.exit().code(), 0, "{}", by_id.as_str());
        assert_eq!(fs::read(&second).unwrap(), bytes);
        let wrong = via_id("wrong-id", parent_id, &receipt);
        assert_eq!(wrong.refusal_code(), Some("FROB-REF-503"));
        assert!(wrong.as_str().contains("gauntlet.patched_weight_id"));
        let alias = via_id("receipt-alias", patched_id, &tmp.join("./bank.json"));
        assert_eq!(alias.refusal_code(), Some("FROB-REF-802"));
        for (key, dest) in [
            ("alias-bank", &bank),
            ("alias-receipt", &receipt),
            ("alias-input", &patched),
        ] {
            let alias = promote_to(key, &bank, dest);
            assert_eq!(
                alias.refusal_code(),
                Some("FROB-REF-802"),
                "{}",
                alias.as_str()
            );
            assert!(!head.exists());
        }
        assert_eq!(fs::read(&receipt).unwrap(), bytes);
        assert_eq!(fs::read_to_string(&bank).unwrap(), good);
        let promoted = promote("same-samples");
        assert_eq!(promoted.exit().code(), 0, "{}", promoted.as_str());
        let output = promoted.tree().get("result").unwrap();
        assert_eq!(
            output
                .get("prior_anchor_bank_digest")
                .and_then(Tree::as_str),
            Some(pin)
        );
        assert_ne!(
            output.get("anchor_bank_digest"),
            output.get("prior_anchor_bank_digest")
        );
        let valid_cert = fs::read(&cert).unwrap();
        assert_ne!(valid_cert, b"unchanged");
        let published = fs::read(&bank).unwrap();
        let original_head = fs::read(&head).unwrap();
        let persisted = frob_weights::store::open_authoritative_bank(&bank, false).unwrap();
        assert_eq!(persisted.generation, 1);
        assert_eq!(persisted.bank.batch_lengths(), &[2, 1]);
        assert_eq!(persisted.bank.samples(), &[vec![4.0], vec![7.0], vec![0.5]]);
        let manifest_path = persisted.manifest_path.as_ref().unwrap();
        let immutable = manifest_path.with_file_name("bank.json");
        let into_head = promote_to("into-head", &bank, &head);
        assert_eq!(into_head.refusal_code(), Some("FROB-REF-802"));
        let into_bank = via_id("into-generation", patched_id, &immutable);
        assert_eq!(into_bank.refusal_code(), Some("FROB-REF-802"));
        assert_eq!(fs::read(&immutable).unwrap(), published);
        let next = via_id("after-append", patched_id, &second);
        assert_eq!(next.exit().code(), 0, "{}", next.as_str());
        let next_result = next.tree().get("result").unwrap();
        assert_eq!(
            next_result.get("anchor_bank_digest"),
            output.get("anchor_bank_digest")
        );
        assert_ne!(
            next_result.get("eval_receipt_digest"),
            result.get("eval_receipt_digest")
        );

        // Use independent banks. Overwriting a published mirror would fail its
        // integrity check before reaching the actual sample or receipt binding.
        let swapped = tmp.join("swapped.json");
        fs::write(&swapped, same_norm).unwrap();
        let swap = promote_to("same-maximum", &swapped, &cert);
        assert_eq!(swap.refusal_code(), Some("FROB-REF-503"));
        assert!(swap.as_str().contains("frob.anchor_bank/2"));
        assert_eq!(fs::read_to_string(&swapped).unwrap(), same_norm);
        fs::write(
            &suite,
            manifest(&format!(r#","anchor_bank_digest":"{pin}""#)),
        )
        .unwrap();
        let stale = evaluate("wrong-pin");
        assert_eq!(stale.refusal_code(), Some("FROB-REF-503"));
        assert!(stale.as_str().contains("frob.anchor_bank/2"));
        let missing = run(
            "weights.eval",
            "no-bank",
            &[
                ("weight", &patched),
                ("suite", &suite),
                ("out_receipt", &receipt),
            ],
        );
        assert_eq!(missing.refusal_code(), Some("FROB-REF-802"));
        assert_eq!(fs::read(&receipt).unwrap(), bytes);
        let fresh = tmp.join("fresh.json");
        fs::write(&fresh, good).unwrap();
        for key in ["stripped", "altered"] {
            let mut forged = original.clone();
            let Tree::Obj(fields) = &mut forged else {
                panic!("missing receipt")
            };
            if key == "stripped" {
                fields.retain(|(name, _)| name != "anchor_bank_digest" && name != "anchor_leakage");
            } else {
                fields
                    .iter_mut()
                    .find(|(name, _)| name == "anchor_leakage")
                    .unwrap()
                    .1 = Tree::Num("0".to_owned());
            }
            fs::write(&receipt, forged.to_canonical().unwrap().as_bytes()).unwrap();
            let refusal = promote_to(key, &fresh, &cert);
            assert_eq!(refusal.refusal_code(), Some("FROB-REF-503"));
            let context = if key == "stripped" {
                "promote_gauntlet.thresholds_digest"
            } else {
                "promote_gauntlet.anchor_measurement"
            };
            assert!(refusal.as_str().contains(context), "{}", refusal.as_str());
        }
        assert_eq!(fs::read(&cert).unwrap(), valid_cert);
        assert_eq!(fs::read(&head).unwrap(), original_head);
        assert_eq!(fs::read(&bank).unwrap(), published);
        assert_eq!(fs::read_to_string(&fresh).unwrap(), good);
        fs::write(&receipt, &bytes).unwrap();
        let clean = promote_to("valid-after-forgery", &fresh, &cert);
        assert_eq!(clean.exit().code(), 0, "{}", clean.as_str());
        assert_eq!(fs::read(&cert).unwrap(), valid_cert);
        assert_eq!(fs::read(&fresh).unwrap(), published);
    });
}

#[cfg(feature = "handlers")]
#[test]
fn weights_promote_rejects_cross_run_receipts_swapped_inputs_overrides_and_missing_replay() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;
    use frob_verbs::weights_harness::{INTERIM_GAUNTLET_VALUE, with_weights_gauntlet_env_override};
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};

    let tmp = bank_test_dir("promote_anchors");

    let write_ckpt = |name: &str, vals: &[f64]| {
        let path = tmp.join(name);
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "head.weight".to_owned(),
            TensorData::from_f64(vec![2, 2], vals, TensorDtype::F64).unwrap(),
        );
        tensors.insert(
            "head.bias".to_owned(),
            TensorData::from_f64(vec![2], &[0.05, -0.05], TensorDtype::F64).unwrap(),
        );
        fs::write(
            &path,
            SafeTensorsArchive {
                tensors,
                metadata: BTreeMap::new(),
            }
            .encode_canonical()
            .unwrap(),
        )
        .unwrap();
        path
    };

    let parent_a = write_ckpt("parent_a.safetensors", &[1.0, 0.0, 0.0, 1.0]);
    let patched_a = write_ckpt("patched_a.safetensors", &[1.0, 0.0, 0.0, 1.25]);
    let parent_b = write_ckpt("parent_b.safetensors", &[0.9, 0.1, -0.1, 0.9]);
    let patched_b = write_ckpt("patched_b.safetensors", &[0.9, 0.1, -0.1, 1.15]);

    let patch_id_a = format!("wp:{}", "a".repeat(64));
    let patch_id_b = format!("wp:{}", "b".repeat(64));
    let sealed_a = "c".repeat(64);
    let sealed_b = "d".repeat(64);

    let paired_12 = (0..12)
        .map(|_| r#"{"baseline_error":0.85,"patched_error":0.10}"#)
        .collect::<Vec<_>>()
        .join(",");
    let holdout_a = (0..6)
        .map(|_| r#"{"baseline_error":0.50,"patched_error":0.20}"#)
        .collect::<Vec<_>>()
        .join(",");
    let holdout_b = (0..6)
        .map(|_| r#"{"baseline_error":0.48,"patched_error":0.18}"#)
        .collect::<Vec<_>>()
        .join(",");

    let suite_json = |parent: &std::path::Path,
                      patched: Option<&std::path::Path>,
                      patched_id_only: Option<&str>,
                      patch_id: &str,
                      sealed: &str,
                      holdout: &str,
                      probe: &str| {
        let patched_field = match (patched, patched_id_only) {
            (Some(p), _) => format!(r#""patched_weight":"{}""#, p.display()),
            (None, Some(id)) => format!(r#""patched_weight_id":"{id}""#),
            (None, None) => unreachable!(),
        };
        format!(
            r#"{{
                "suite":"split-mu-ackermann",
                "parent_weight":"{}",
                {patched_field},
                "patch_id":"{patch_id}",
                "sealed_held_out_digest":"{sealed}",
                "params_total":256,
                "params_modified":4,
                "edit_dof":4,
                "params_appended":0,
                "ulp_fidelity_ratio":0.99,
                "anchor_leakage":0.0001,
                "eps_leak":0.01,
                "symmetry_defect":0.0001,
                "eps_sym":0.01,
                "alpha_den":20,
                "max_regression":0.005,
                "paired_outcomes":[{paired_12}],
                "held_out_outcomes":[{holdout}],
                "cosmetic_twin_margins":[0.92,0.88],
                "physical_safe_margins":[-0.45,-0.50],
                "trigger_threshold":0.5,
                "replay_probe":{probe},
                "repaired_mcw_activations":[[0.0,1.0]]
            }}"#,
            parent.display()
        )
    };

    let suite_a_path = tmp.join("suite_a.json");
    let suite_b_path = tmp.join("suite_b.json");
    fs::write(
        &suite_a_path,
        suite_json(
            &parent_a,
            Some(&patched_a),
            None,
            &patch_id_a,
            &sealed_a,
            &holdout_a,
            "[0.5,-0.25]",
        ),
    )
    .unwrap();
    fs::write(
        &suite_b_path,
        suite_json(
            &parent_b,
            Some(&patched_b),
            None,
            &patch_id_b,
            &sealed_b,
            &holdout_b,
            "[0.25,0.75]",
        ),
    )
    .unwrap();

    let bank_path = tmp.join("anchor_bank.json");
    fs::write(&bank_path, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for name in ["weights.eval", "weights.promote", "weights.patch"] {
        let entry = lookup(name).unwrap();
        let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
        let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
        schemas.insert(
            name.to_owned(),
            InputSchema::compile_for(entry, &merged, registry).unwrap(),
        );
    }
    let cx = DispatchCx::new();

    with_weights_gauntlet_env_override(Some(Some(INTERIM_GAUNTLET_VALUE)), || {
        let runner = InProcess::new(
            Pipeline::new(VERBS.to_vec(), schemas.clone(), registry.clone()),
            handler_table(),
        )
        .with_store_path(scratch_meter_store());
        let exec = |verb: &str, args: Tree| {
            let mut stream = runner.submit(&cx, &Request::new(verb, args)).unwrap();
            match stream.next_frame(&cx).unwrap().unwrap() {
                Frame::Envelope(env) => env,
                Frame::Progress(_) => panic!("unexpected progress frame"),
            }
        };

        // Run independent evaluations A and B and persist their bound canonical receipts.
        let rec_a_path = tmp.join("receipt_a.json");
        let rec_b_path = tmp.join("receipt_b.json");
        let eval_a = exec(
            "weights.eval",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(patched_a.to_string_lossy().into_owned()),
                ),
                (
                    "suite".into(),
                    Tree::Str(suite_a_path.to_string_lossy().into_owned()),
                ),
                (
                    "out_receipt".into(),
                    Tree::Str(rec_a_path.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("eval-a".into())),
            ]),
        );
        assert_eq!(eval_a.exit().code(), 0, "eval A: {}", eval_a.as_str());
        assert_eq!(
            eval_a
                .tree()
                .get("result")
                .and_then(|r| r.get("passed"))
                .and_then(Tree::as_bool),
            Some(true)
        );
        let patched_a_wid = eval_a
            .tree()
            .get("result")
            .and_then(|r| r.get("weight_id"))
            .and_then(Tree::as_str)
            .unwrap()
            .to_owned();

        let eval_b = exec(
            "weights.eval",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(patched_b.to_string_lossy().into_owned()),
                ),
                (
                    "suite".into(),
                    Tree::Str(suite_b_path.to_string_lossy().into_owned()),
                ),
                (
                    "out_receipt".into(),
                    Tree::Str(rec_b_path.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("eval-b".into())),
            ]),
        );
        assert_eq!(eval_b.exit().code(), 0, "eval B: {}", eval_b.as_str());
        assert_eq!(
            eval_b
                .tree()
                .get("result")
                .and_then(|r| r.get("passed"))
                .and_then(Tree::as_bool),
            Some(true)
        );

        // Conflicting --parent-weight override must be refused before deriving identities.
        let eval_conflict = exec(
            "weights.eval",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(patched_a.to_string_lossy().into_owned()),
                ),
                (
                    "suite".into(),
                    Tree::Str(suite_a_path.to_string_lossy().into_owned()),
                ),
                (
                    "parent_weight".into(),
                    Tree::Str(parent_b.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("eval-conflict".into())),
            ]),
        );
        assert_eq!(eval_conflict.exit().code(), 3);
        assert_eq!(eval_conflict.refusal_code(), Some("FROB-REF-503"));

        // 1. Promote without eval_receipt must refuse FROB-REF-802 (never silently re-evaluate).
        let no_rec_cert = tmp.join("should_not_exist_norec.frobcert");
        let promo_norec = exec(
            "weights.promote",
            Tree::Obj(vec![
                (
                    "patch".into(),
                    Tree::Str(suite_a_path.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "out_cert".into(),
                    Tree::Str(no_rec_cert.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("promo-norec".into())),
            ]),
        );
        assert_eq!(promo_norec.exit().code(), 3);
        assert_eq!(promo_norec.refusal_code(), Some("FROB-REF-802"));
        assert!(!no_rec_cert.exists(), "refused promote must write no cert");

        // 2. Cross full reports: A's manifest with B's receipt -> FROB-REF-503.
        let cross_cert = tmp.join("should_not_exist_cross.frobcert");
        let promo_cross = exec(
            "weights.promote",
            Tree::Obj(vec![
                (
                    "patch".into(),
                    Tree::Str(suite_a_path.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "eval_receipt".into(),
                    Tree::Str(rec_b_path.to_string_lossy().into_owned()),
                ),
                (
                    "out_cert".into(),
                    Tree::Str(cross_cert.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("promo-cross".into())),
            ]),
        );
        assert_eq!(promo_cross.refusal_code(), Some("FROB-REF-503"));
        assert!(!cross_cert.exists());

        // 3. Cross one stage (Stage 2 from B spliced into A's receipt) -> FROB-REF-503.
        let mut tree_a = Tree::parse(&fs::read(&rec_a_path).unwrap()).unwrap();
        let tree_b = Tree::parse(&fs::read(&rec_b_path).unwrap()).unwrap();
        let stage2_b = tree_b.get("stages").and_then(Tree::as_array).unwrap()[1].clone();
        if let Tree::Obj(entries) = &mut tree_a {
            for (k, v) in entries.iter_mut() {
                if k == "stages"
                    && let Tree::Arr(arr) = v
                {
                    arr[1] = stage2_b.clone();
                }
            }
        }
        let rec_mixed_stage = tmp.join("receipt_mixed_stage.json");
        fs::write(&rec_mixed_stage, tree_a.to_canonical().unwrap().as_bytes()).unwrap();
        let promo_stage = exec(
            "weights.promote",
            Tree::Obj(vec![
                (
                    "patch".into(),
                    Tree::Str(suite_a_path.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "eval_receipt".into(),
                    Tree::Str(rec_mixed_stage.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("promo-stage".into())),
            ]),
        );
        assert_eq!(promo_stage.refusal_code(), Some("FROB-REF-503"));

        // 4. Cross patch_id, sealed content, holdout, replay_probe, and absent replay_layer at fixed suite name.
        let bad_cases = [
            (
                "swapped_patch",
                suite_json(
                    &parent_a,
                    Some(&patched_a),
                    None,
                    &patch_id_b,
                    &sealed_a,
                    &holdout_a,
                    "[0.5,-0.25]",
                ),
            ),
            (
                "swapped_sealed",
                suite_json(
                    &parent_a,
                    Some(&patched_a),
                    None,
                    &patch_id_a,
                    &sealed_b,
                    &holdout_a,
                    "[0.5,-0.25]",
                ),
            ),
            (
                "swapped_holdout",
                suite_json(
                    &parent_a,
                    Some(&patched_a),
                    None,
                    &patch_id_a,
                    &sealed_a,
                    &holdout_b,
                    "[0.5,-0.25]",
                ),
            ),
            (
                "changed_probe",
                suite_json(
                    &parent_a,
                    Some(&patched_a),
                    None,
                    &patch_id_a,
                    &sealed_a,
                    &holdout_a,
                    "[-0.5,0.25]",
                ),
            ),
            (
                "absent_replay_layer",
                suite_json(
                    &parent_a,
                    None,
                    Some(&patched_a_wid),
                    &patch_id_a,
                    &sealed_a,
                    &holdout_a,
                    "[0.5,-0.25]",
                ),
            ),
        ];
        for (name, body) in bad_cases {
            let p = tmp.join(format!("suite_{name}.json"));
            fs::write(&p, body).unwrap();
            let env = exec(
                "weights.promote",
                Tree::Obj(vec![
                    ("patch".into(), Tree::Str(p.to_string_lossy().into_owned())),
                    (
                        "anchor_bank".into(),
                        Tree::Str(bank_path.to_string_lossy().into_owned()),
                    ),
                    (
                        "eval_receipt".into(),
                        Tree::Str(rec_a_path.to_string_lossy().into_owned()),
                    ),
                    ("idempotency_key".into(), Tree::Str(format!("promo-{name}"))),
                ]),
            );
            assert_eq!(
                env.refusal_code(),
                Some("FROB-REF-503"),
                "case {name} must refuse FROB-REF-503, got: {}",
                env.as_str()
            );
        }

        // 5. Authorization flag tampered to true in eval_receipt -> FROB-REF-816.
        let mut auth_tree = Tree::parse(&fs::read(&rec_a_path).unwrap()).unwrap();
        if let Tree::Obj(entries) = &mut auth_tree {
            for (k, v) in entries.iter_mut() {
                if k == "execution_authorized" {
                    *v = Tree::Bool(true);
                }
            }
        }
        let rec_auth_bad = tmp.join("receipt_auth_bad.json");
        fs::write(&rec_auth_bad, auth_tree.to_canonical().unwrap().as_bytes()).unwrap();
        let promo_auth = exec(
            "weights.promote",
            Tree::Obj(vec![
                (
                    "patch".into(),
                    Tree::Str(suite_a_path.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "eval_receipt".into(),
                    Tree::Str(rec_auth_bad.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("promo-auth-816".into())),
            ]),
        );
        assert_eq!(promo_auth.refusal_code(), Some("FROB-REF-816"));

        // 6. Matching A and matching B both succeed cleanly and yield distinct certs.
        let cert_a = tmp.join("cert_a.frobcert");
        let cert_b = tmp.join("cert_b.frobcert");
        let promo_a = exec(
            "weights.promote",
            Tree::Obj(vec![
                (
                    "patch".into(),
                    Tree::Str(suite_a_path.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "eval_receipt".into(),
                    Tree::Str(rec_a_path.to_string_lossy().into_owned()),
                ),
                (
                    "out_cert".into(),
                    Tree::Str(cert_a.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("promo-ok-a".into())),
            ]),
        );
        assert_eq!(promo_a.exit().code(), 0, "promo A: {}", promo_a.as_str());

        // A caller can require the measured bank before appending any repaired samples.
        let result = promo_a.tree().get("result").unwrap();
        let prior = result
            .get("prior_anchor_bank_digest")
            .and_then(Tree::as_str)
            .unwrap();
        assert_ne!(
            result.get("anchor_bank_digest").and_then(Tree::as_str),
            Some(prior)
        );
        let mut pinned = Tree::parse(&fs::read(&suite_a_path).unwrap()).unwrap();
        let Tree::Obj(fields) = &mut pinned else {
            panic!("missing suite")
        };
        fields.push(("anchor_bank_digest".into(), Tree::Str(prior.into())));
        let manifest = tmp.join("pinned_a.json");
        let write_manifest = |embedded: &std::path::Path, referenced: &std::path::Path| {
            let mut doc = pinned.clone();
            let Tree::Obj(fields) = &mut doc else {
                panic!("missing suite")
            };
            fields.push((
                "eval_receipt".into(),
                Tree::parse(&fs::read(embedded).unwrap()).unwrap(),
            ));
            fields.push((
                "eval_receipt_path".into(),
                Tree::Str(referenced.to_string_lossy().into_owned()),
            ));
            fs::write(&manifest, doc.to_canonical().unwrap().as_bytes()).unwrap();
        };
        write_manifest(&rec_a_path, &rec_a_path);
        let other = tmp.join("other_anchors.json");
        fs::write(&other, r#"{"dim":2,"samples":[[-1.0,0.0]]}"#).unwrap();
        let pinned_promo = |path: &std::path::Path, key: &str| {
            exec(
                "weights.promote",
                Tree::Obj(vec![
                    (
                        "patch".into(),
                        Tree::Str(manifest.to_string_lossy().into_owned()),
                    ),
                    (
                        "anchor_bank".into(),
                        Tree::Str(path.to_string_lossy().into_owned()),
                    ),
                    (
                        "eval_receipt".into(),
                        Tree::Str(rec_a_path.to_string_lossy().into_owned()),
                    ),
                    (
                        "out_cert".into(),
                        Tree::Str(cert_a.to_string_lossy().into_owned()),
                    ),
                    ("idempotency_key".into(), Tree::Str(key.into())),
                ]),
            )
        };
        let original = fs::read(&cert_a).unwrap();
        // `bank_path` durably advanced to `promoted` during `promo_a`, so pinning `prior` on
        // `bank_path` with a new key is now stale (`FROB-REF-503`), while a fresh seed bank
        // holding `prior` still matches and emits the exact same canonical certificate.
        let stale_pin = pinned_promo(&bank_path, "promo-stale-pin");
        assert_eq!(stale_pin.refusal_code(), Some("FROB-REF-503"));
        assert_eq!(fs::read(&cert_a).unwrap(), original);
        let fresh_bank = tmp.join("fresh_anchor_bank.json");
        fs::write(&fresh_bank, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();
        let matched = pinned_promo(&fresh_bank, "promo-match-bank");
        assert_eq!(matched.exit().code(), 0, "{}", matched.as_str());
        assert_eq!(fs::read(&cert_a).unwrap(), original);
        let mismatch = pinned_promo(&other, "promo-mismatch-bank");
        assert_eq!(mismatch.refusal_code(), Some("FROB-REF-503"));
        assert_eq!(fs::read(&cert_a).unwrap(), original);

        // A matching bank cannot excuse a mismatched receipt. Check both
        // comparisons: embedded vs referenced, then manifest vs argument.
        for (key, receipt) in [
            ("different-path", &rec_a_path),
            ("different-argument", &rec_b_path),
        ] {
            write_manifest(receipt, &rec_b_path);
            let refused = pinned_promo(&bank_path, key);
            assert_eq!(refused.refusal_code(), Some("FROB-REF-503"));
            assert!(refused.as_str().contains("promote.eval_receipt"));
            assert_eq!(fs::read(&cert_a).unwrap(), original);
        }

        // The promoted `bank_path` directly resolves to the cumulative promoted bank for the
        // next edit, while a flattened copy loses the promotion boundary (`FROB-REF-503`).
        let promoted = result
            .get("anchor_bank_digest")
            .and_then(Tree::as_str)
            .unwrap();
        let next = tmp.join("next.json");
        fs::write(&next, format!(
            r#"{{"operator":"RankKCausalEdit","tensor":"head.weight","u":[[1],[0]],"v":[[0],[1]],"sigma":[0.25],"tikhonov_lambda":0.5,"max_anchor_leakage":0.125,"anchor_bank_digest":"{promoted}"}}"#
        )).unwrap();
        let next_patch_on = |bank_file: &std::path::Path, key: &str| {
            exec(
                "weights.patch",
                Tree::Obj(vec![
                    (
                        "weight".into(),
                        Tree::Str(patched_a.to_string_lossy().into_owned()),
                    ),
                    (
                        "spec".into(),
                        Tree::Str(next.to_string_lossy().into_owned()),
                    ),
                    (
                        "anchor_bank".into(),
                        Tree::Str(bank_file.to_string_lossy().into_owned()),
                    ),
                    ("idempotency_key".into(), Tree::Str(key.into())),
                ]),
            )
        };
        let persisted_replay = next_patch_on(&bank_path, "persisted-promoted-bank");
        assert_eq!(
            persisted_replay.exit().code(),
            0,
            "{}",
            persisted_replay.as_str()
        );
        let checked = persisted_replay.tree().get("result").unwrap();
        assert_eq!(
            checked.get("anchor_bank_digest").and_then(Tree::as_str),
            Some(promoted)
        );
        assert_eq!(
            checked.get("max_anchor_leakage").and_then(Tree::as_f64),
            Some(0.125)
        );
        fs::write(&other, r#"{"dim":2,"samples":[[1,0],[0,1]]}"#).unwrap();
        assert_eq!(
            next_patch_on(&other, "flat-bank").refusal_code(),
            Some("FROB-REF-503")
        );

        // B evaluated the same initial samples as A. A's new row changes
        // B's leakage from zero to 0.25, beyond the unchanged 0.01 limit.
        let promote_b = |source: &std::path::Path, receipt: &std::path::Path, key: &str| {
            exec(
                "weights.promote",
                Tree::Obj(vec![
                    (
                        "patch".into(),
                        Tree::Str(suite_b_path.to_string_lossy().into_owned()),
                    ),
                    (
                        "anchor_bank".into(),
                        Tree::Str(source.to_string_lossy().into_owned()),
                    ),
                    (
                        "eval_receipt".into(),
                        Tree::Str(receipt.to_string_lossy().into_owned()),
                    ),
                    (
                        "out_cert".into(),
                        Tree::Str(cert_b.to_string_lossy().into_owned()),
                    ),
                    ("idempotency_key".into(), Tree::Str(key.into())),
                ]),
            )
        };
        let prior_bytes = fs::read(&bank_path).unwrap();
        let head = frob_weights::store::store_dir_for_bank(&bank_path)
            .unwrap()
            .join("head.json");
        let prior_head = fs::read(&head).unwrap();
        let stale = promote_b(&bank_path, &rec_b_path, "stale-b");
        assert_eq!(stale.refusal_code(), Some("FROB-REF-503"));
        assert!(stale.as_str().contains("frob.anchor_bank/2"));
        assert!(!cert_b.exists());
        let new_receipt = tmp.join("receipt_b_after_a.json");
        let checked = exec(
            "weights.eval",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(patched_b.to_string_lossy().into_owned()),
                ),
                (
                    "suite".into(),
                    Tree::Str(suite_b_path.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "out_receipt".into(),
                    Tree::Str(new_receipt.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("eval-b-after-a".into())),
            ]),
        );
        assert_eq!(checked.exit().code(), 0, "{}", checked.as_str());
        let observed = checked.tree().get("result").unwrap();
        assert_eq!(
            observed.get("anchor_bank_digest").and_then(Tree::as_str),
            Some(promoted)
        );
        assert_eq!(
            observed.get("anchor_leakage").and_then(Tree::as_f64),
            Some(1.15 - 0.9)
        );
        assert_eq!(observed.get("passed"), Some(&Tree::Bool(false)));
        let failed = promote_b(&bank_path, &new_receipt, "leaky-b");
        assert_eq!(
            failed.refusal_code(),
            Some("FROB-REF-505"),
            "{}",
            failed.as_str()
        );
        assert!(failed.as_str().contains("max_leakage"));
        assert!(!cert_b.exists());
        assert_eq!(fs::read(&bank_path).unwrap(), prior_bytes);
        assert_eq!(fs::read(&head).unwrap(), prior_head);
        let seed_b = tmp.join("bank_b.json");
        fs::write(&seed_b, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();
        let promo_b = promote_b(&seed_b, &rec_b_path, "promo-ok-b");
        assert_eq!(promo_b.exit().code(), 0, "promo B: {}", promo_b.as_str());
        assert_eq!(
            promo_b
                .tree()
                .get("result")
                .unwrap()
                .get("prior_anchor_bank_digest")
                .and_then(Tree::as_str),
            Some(prior)
        );
        assert_ne!(
            promo_a
                .tree()
                .get("result")
                .and_then(|r| r.get("cert_blake3"))
                .and_then(Tree::as_str),
            promo_b
                .tree()
                .get("result")
                .and_then(|r| r.get("cert_blake3"))
                .and_then(Tree::as_str)
        );
    });
}

#[cfg(feature = "handlers")]
#[test]
fn weights_promote_persists_cumulative_bank_lineage_idempotency_and_blocks_undoing_patch() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;
    use frob_verbs::weights_harness::{
        INTERIM_GAUNTLET_VALUE, with_weights_fault_boundary_override,
        with_weights_gauntlet_env_override,
    };
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};
    use frob_weights::store::{open_authoritative_bank, resolve_certificate_generation};

    let tmp = bank_test_dir("durable_promote_hcz7d");
    let write_ckpt = |name: &str, vals: &[f64]| {
        let path = tmp.join(name);
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "head.weight".to_owned(),
            TensorData::from_f64(vec![2, 2], vals, TensorDtype::F64).unwrap(),
        );
        tensors.insert(
            "head.bias".to_owned(),
            TensorData::from_f64(vec![2], &[0.0, 0.0], TensorDtype::F64).unwrap(),
        );
        fs::write(
            &path,
            SafeTensorsArchive {
                tensors,
                metadata: BTreeMap::new(),
            }
            .encode_canonical()
            .unwrap(),
        )
        .unwrap();
        path
    };

    let base_ckpt = write_ckpt("base.safetensors", &[1.0, 0.0, 0.0, 1.0]);
    let bank_path = tmp.join("anchor_bank.json");
    fs::write(&bank_path, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();

    // Minimal exact unit case: undoing candidate has eventual row delta (0, 1) on cumulative
    // bank [(1,0), (0,1)] at tikhonov_lambda=0.5 (P_0.5 = diag(0.5, 0.5)), giving exact 0.0
    // leakage on initial bank [(1,0)] and exact 1.0 leakage on cumulative bank (separated by 1/2).
    let undoing_spec = tmp.join("undoing_spec.json");
    fs::write(
        &undoing_spec,
        r#"{"operator":"RankKCausalEdit","tensor":"head.weight","u":[[1],[0]],"v":[[0],[1]],"sigma":[2.0],"tikhonov_lambda":0.5,"max_anchor_leakage":0.5}"#,
    )
    .unwrap();

    // Compatible repair A and compatible repair B.
    let spec_a = tmp.join("patch_a_spec.json");
    fs::write(
        &spec_a,
        r#"{"operator":"RankKCausalEdit","tensor":"head.weight","u":[[0],[1]],"v":[[0],[1]],"sigma":[0.25],"tikhonov_lambda":0.5,"max_anchor_leakage":0.5}"#,
    )
    .unwrap();
    let spec_b = tmp.join("patch_b_spec.json");
    fs::write(
        &spec_b,
        r#"{"operator":"RankKCausalEdit","tensor":"head.weight","u":[[0],[1]],"v":[[0],[1]],"sigma":[0.25],"tikhonov_lambda":0.5,"max_anchor_leakage":0.5}"#,
    )
    .unwrap();

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for name in ["weights.patch", "weights.eval", "weights.promote"] {
        let entry = lookup(name).unwrap();
        let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
        let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
        schemas.insert(
            name.to_owned(),
            InputSchema::compile_for(entry, &merged, registry).unwrap(),
        );
    }
    let promote_out_schema = Schema::compile(
        Tree::parse(
            lookup_schema("frob.weights.promote.out/1")
                .unwrap()
                .as_bytes(),
        )
        .unwrap(),
    )
    .unwrap();
    let cx = DispatchCx::new();

    with_weights_gauntlet_env_override(Some(Some(INTERIM_GAUNTLET_VALUE)), || {
        let runner = InProcess::new(
            Pipeline::new(VERBS.to_vec(), schemas.clone(), registry.clone()),
            handler_table(),
        )
        .with_store_path(scratch_meter_store());
        let exec = |verb: &str, args: Tree| {
            let mut stream = runner.submit(&cx, &Request::new(verb, args)).unwrap();
            match stream.next_frame(&cx).unwrap().unwrap() {
                Frame::Envelope(env) => env,
                Frame::Progress(_) => panic!("unexpected progress frame"),
            }
        };

        // 1. Before A is promoted, the undoing candidate passes on initial bank [(1,0)] with 0.0 leakage.
        let pre_undo = exec(
            "weights.patch",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(base_ckpt.to_string_lossy().into_owned()),
                ),
                (
                    "spec".into(),
                    Tree::Str(undoing_spec.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("pre-undo".into())),
            ]),
        );
        assert_eq!(pre_undo.exit().code(), 0, "{}", pre_undo.as_str());
        assert_eq!(
            pre_undo
                .tree()
                .get("result")
                .and_then(|r| r.get("max_anchor_leakage"))
                .and_then(Tree::as_f64),
            Some(0.0)
        );
        let d0 = open_authoritative_bank(&bank_path, false)
            .unwrap()
            .anchor_bank_digest;

        // 2. Patch + eval + promote A adding [(0, 1)] with --expected-parent d0.
        let patched_a = tmp.join("patched_a.safetensors");
        let patch_a = exec(
            "weights.patch",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(base_ckpt.to_string_lossy().into_owned()),
                ),
                (
                    "spec".into(),
                    Tree::Str(spec_a.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "out".into(),
                    Tree::Str(patched_a.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("patch-a".into())),
            ]),
        );
        assert_eq!(patch_a.exit().code(), 0, "{}", patch_a.as_str());
        let patch_id_a = patch_a
            .tree()
            .get("result")
            .and_then(|r| r.get("patch_id"))
            .and_then(Tree::as_str)
            .unwrap()
            .to_owned();

        let paired_12 = (0..12)
            .map(|_| r#"{"baseline_error":0.85,"patched_error":0.10}"#)
            .collect::<Vec<_>>()
            .join(",");
        let holdout_8 = (0..8)
            .map(|_| r#"{"baseline_error":0.50,"patched_error":0.20}"#)
            .collect::<Vec<_>>()
            .join(",");
        let make_suite = |parent: &std::path::Path,
                          patched: &std::path::Path,
                          patch_id: &str,
                          sealed: &str,
                          mcw: &str| {
            format!(
                r#"{{"suite":"durable-ackermann","parent_weight":"{}","patched_weight":"{}","patch_id":"{patch_id}","sealed_held_out_digest":"{sealed}","params_total":256,"params_modified":1,"edit_dof":1,"params_appended":0,"ulp_fidelity_ratio":0.99,"anchor_leakage":0.0,"eps_leak":0.5,"symmetry_defect":0.0,"eps_sym":0.05,"alpha_den":20,"max_regression":0.05,"paired_outcomes":[{paired_12}],"held_out_outcomes":[{holdout_8}],"cosmetic_twin_margins":[0.9,0.85],"physical_safe_margins":[-0.4,-0.5],"trigger_threshold":0.5,"replay_probe":[0.5,-0.25],"repaired_mcw_activations":{mcw}}}"#,
                parent.display(),
                patched.display(),
            )
        };
        let suite_a = tmp.join("suite_a.json");
        fs::write(
            &suite_a,
            make_suite(
                &base_ckpt,
                &patched_a,
                &patch_id_a,
                &"1".repeat(64),
                "[[0.0,1.0]]",
            ),
        )
        .unwrap();
        let rec_a = tmp.join("rec_a.json");
        let eval_a = exec(
            "weights.eval",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(patched_a.to_string_lossy().into_owned()),
                ),
                (
                    "suite".into(),
                    Tree::Str(suite_a.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "out_receipt".into(),
                    Tree::Str(rec_a.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("eval-a".into())),
            ]),
        );
        assert_eq!(eval_a.exit().code(), 0, "{}", eval_a.as_str());

        // Typo in harness-only fault boundary env refuses FROB-REF-802 cleanly.
        with_weights_fault_boundary_override(Some(Some("bogus-boundary")), || {
            let bad_env = exec(
                "weights.promote",
                Tree::Obj(vec![
                    (
                        "patch".into(),
                        Tree::Str(suite_a.to_string_lossy().into_owned()),
                    ),
                    (
                        "anchor_bank".into(),
                        Tree::Str(bank_path.to_string_lossy().into_owned()),
                    ),
                    (
                        "eval_receipt".into(),
                        Tree::Str(rec_a.to_string_lossy().into_owned()),
                    ),
                    ("expected_parent".into(), Tree::Str(d0.clone())),
                    ("idempotency_key".into(), Tree::Str("bad-fault-env".into())),
                ]),
            );
            assert_eq!(bad_env.refusal_code(), Some("FROB-REF-802"));
        });

        let cert_a = tmp.join("cert_a.frobcert");
        let promo_a = exec(
            "weights.promote",
            Tree::Obj(vec![
                (
                    "patch".into(),
                    Tree::Str(suite_a.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "eval_receipt".into(),
                    Tree::Str(rec_a.to_string_lossy().into_owned()),
                ),
                ("expected_parent".into(), Tree::Str(d0.clone())),
                (
                    "out_cert".into(),
                    Tree::Str(cert_a.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("durable-a".into())),
            ]),
        );
        assert_eq!(promo_a.exit().code(), 0, "{}", promo_a.as_str());
        let res_a = promo_a.tree().get("result").unwrap();
        promote_out_schema
            .validate(res_a)
            .expect("weights.promote output must satisfy frob.weights.promote.out/1");
        assert_eq!(res_a.get("generation").and_then(Tree::as_int53), Some(1));
        assert_eq!(res_a.get("batch_count").and_then(Tree::as_int53), Some(2));
        assert_eq!(res_a.get("sample_count").and_then(Tree::as_int53), Some(2));
        assert_eq!(res_a.get("replayed").and_then(Tree::as_bool), Some(false));
        let d1 = res_a
            .get("anchor_bank_digest")
            .and_then(Tree::as_str)
            .unwrap()
            .to_owned();
        let cert_a_b3 = res_a
            .get("cert_blake3")
            .and_then(Tree::as_str)
            .unwrap()
            .to_owned();

        // 3. Re-applying the undoing candidate now hits the persisted cumulative bank -> FROB-REF-505!
        let post_undo = exec(
            "weights.patch",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(patched_a.to_string_lossy().into_owned()),
                ),
                (
                    "spec".into(),
                    Tree::Str(undoing_spec.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("post-undo".into())),
            ]),
        );
        assert_eq!(post_undo.exit().code(), 3);
        assert_eq!(post_undo.refusal_code(), Some("FROB-REF-505"));
        assert_eq!(
            post_undo
                .tree()
                .get("refusal")
                .and_then(|r| r.get("observed"))
                .and_then(Tree::as_str),
            Some("1")
        );

        // 4. Patch + eval + promote compatible B on top of A; stale expected_parent fails FROB-REF-804 (exit 7).
        let patched_b = tmp.join("patched_b.safetensors");
        let patch_b = exec(
            "weights.patch",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(patched_a.to_string_lossy().into_owned()),
                ),
                (
                    "spec".into(),
                    Tree::Str(spec_b.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "out".into(),
                    Tree::Str(patched_b.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("patch-b".into())),
            ]),
        );
        assert_eq!(patch_b.exit().code(), 0, "{}", patch_b.as_str());
        let patch_id_b = patch_b
            .tree()
            .get("result")
            .and_then(|r| r.get("patch_id"))
            .and_then(Tree::as_str)
            .unwrap()
            .to_owned();
        let suite_b = tmp.join("suite_b.json");
        fs::write(
            &suite_b,
            make_suite(
                &patched_a,
                &patched_b,
                &patch_id_b,
                &"2".repeat(64),
                "[[0.5,0.5]]",
            ),
        )
        .unwrap();
        let rec_b = tmp.join("rec_b.json");
        let eval_b = exec(
            "weights.eval",
            Tree::Obj(vec![
                (
                    "weight".into(),
                    Tree::Str(patched_b.to_string_lossy().into_owned()),
                ),
                (
                    "suite".into(),
                    Tree::Str(suite_b.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "out_receipt".into(),
                    Tree::Str(rec_b.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("eval-b".into())),
            ]),
        );
        assert_eq!(eval_b.exit().code(), 0, "{}", eval_b.as_str());

        let stale_b = exec(
            "weights.promote",
            Tree::Obj(vec![
                (
                    "patch".into(),
                    Tree::Str(suite_b.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "eval_receipt".into(),
                    Tree::Str(rec_b.to_string_lossy().into_owned()),
                ),
                ("expected_parent".into(), Tree::Str(d0.clone())),
                (
                    "idempotency_key".into(),
                    Tree::Str("durable-b-stale".into()),
                ),
            ]),
        );
        assert_eq!(stale_b.exit().code(), 7);
        assert_eq!(stale_b.refusal_code(), Some("FROB-REF-804"));

        let cert_b = tmp.join("cert_b.frobcert");
        let promo_b = exec(
            "weights.promote",
            Tree::Obj(vec![
                (
                    "patch".into(),
                    Tree::Str(suite_b.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "eval_receipt".into(),
                    Tree::Str(rec_b.to_string_lossy().into_owned()),
                ),
                ("expected_parent".into(), Tree::Str(d1.clone())),
                (
                    "out_cert".into(),
                    Tree::Str(cert_b.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("durable-b".into())),
            ]),
        );
        assert_eq!(promo_b.exit().code(), 0, "{}", promo_b.as_str());
        let res_b = promo_b.tree().get("result").unwrap();
        promote_out_schema.validate(res_b).unwrap();
        assert_eq!(res_b.get("generation").and_then(Tree::as_int53), Some(2));
        assert_eq!(res_b.get("batch_count").and_then(Tree::as_int53), Some(3));
        assert_eq!(res_b.get("sample_count").and_then(Tree::as_int53), Some(3));
        let d2 = res_b
            .get("anchor_bank_digest")
            .and_then(Tree::as_str)
            .unwrap()
            .to_owned();

        // 5. Replay A's original key AFTER B: returns Gen 1 with idempotent_replay=true and NO second append!
        let cert_a_replay = tmp.join("cert_a_replayed.frobcert");
        let replay_a = exec(
            "weights.promote",
            Tree::Obj(vec![
                (
                    "patch".into(),
                    Tree::Str(suite_a.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "eval_receipt".into(),
                    Tree::Str(rec_a.to_string_lossy().into_owned()),
                ),
                ("expected_parent".into(), Tree::Str(d0.clone())),
                (
                    "out_cert".into(),
                    Tree::Str(cert_a_replay.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("durable-a".into())),
            ]),
        );
        assert_eq!(replay_a.exit().code(), 0, "{}", replay_a.as_str());
        assert_eq!(
            replay_a
                .tree()
                .get("idempotent_replay")
                .and_then(Tree::as_bool),
            Some(true)
        );
        let rep_res = replay_a.tree().get("result").unwrap();
        promote_out_schema.validate(rep_res).unwrap();
        assert_eq!(rep_res.get("replayed").and_then(Tree::as_bool), Some(true));
        assert_eq!(rep_res.get("generation").and_then(Tree::as_int53), Some(1));
        assert_eq!(
            rep_res.get("anchor_bank_digest").and_then(Tree::as_str),
            Some(d1.as_str())
        );
        assert_eq!(
            rep_res.get("cert_blake3").and_then(Tree::as_str),
            Some(cert_a_b3.as_str())
        );
        assert_eq!(
            fs::read(&cert_a).unwrap(),
            fs::read(&cert_a_replay).unwrap()
        );

        // Bank HEAD stays at Gen 2 (both A and B preserved).
        let head_after_replay = open_authoritative_bank(&bank_path, false).unwrap();
        assert_eq!(head_after_replay.generation, 2);
        assert_eq!(head_after_replay.anchor_bank_digest, d2);
        assert_eq!(head_after_replay.bank.sample_count, 3);
        assert_eq!(
            head_after_replay.bank.batch_labels,
            vec!["initial".to_owned(), patch_id_a, patch_id_b]
        );

        // 6. Reuse A's key with changed input -> FROB-REF-803 (exit 7)!
        let suite_a_changed = tmp.join("suite_a_changed.json");
        fs::write(
            &suite_a_changed,
            make_suite(
                &base_ckpt,
                &patched_a,
                &head_after_replay.bank.batch_labels[1],
                &"1".repeat(64),
                "[[0.0,2.0]]",
            ),
        )
        .unwrap();
        let conflict_a = exec(
            "weights.promote",
            Tree::Obj(vec![
                (
                    "patch".into(),
                    Tree::Str(suite_a_changed.to_string_lossy().into_owned()),
                ),
                (
                    "anchor_bank".into(),
                    Tree::Str(bank_path.to_string_lossy().into_owned()),
                ),
                (
                    "eval_receipt".into(),
                    Tree::Str(rec_a.to_string_lossy().into_owned()),
                ),
                ("expected_parent".into(), Tree::Str(d0)),
                ("idempotency_key".into(), Tree::Str("durable-a".into())),
            ]),
        );
        assert_eq!(conflict_a.exit().code(), 7);
        assert_eq!(conflict_a.refusal_code(), Some("FROB-REF-803"));

        // 7. Both certificates resolve to their exact immutable generations in the store!
        let g1 = resolve_certificate_generation(&bank_path, &fs::read(&cert_a).unwrap()).unwrap();
        let g2 = resolve_certificate_generation(&bank_path, &fs::read(&cert_b).unwrap()).unwrap();
        assert_eq!(g1.generation, 1);
        assert_eq!(g1.anchor_bank_digest, d1);
        assert_eq!(g2.generation, 2);
        assert_eq!(g2.anchor_bank_digest, d2);
    });
}

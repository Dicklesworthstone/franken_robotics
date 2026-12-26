//! `VERBS-wm` registry and M0 live-handler tests (`WP-83`, `GATE-TETHER-02`, `GATE-WM-01`).

use std::collections::{BTreeMap, BTreeSet};

use frob_verbs::envelope::{Schema, Tree, embedded_registry};
use frob_verbs::registry::{
    Kind, MAX_TOOLS_PER_TASK_CLUSTER, Milestone, Tier, VERBS, VerbEntry, lookup, lookup_schema,
    lookup_tool, parse_arguments,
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
            "frob-cluster-wm-meter-{}-{nanos}-{seq}",
            std::process::id()
        ))
        .join("ledger.db")
}

fn wm_rows() -> impl Iterator<Item = &'static VerbEntry> {
    VERBS.iter().filter(|entry| entry.cluster == "wm")
}

#[test]
fn rows_present_exact_ten() {
    let expected = [
        (
            "wm.audit-physics",
            Kind::Run,
            Milestone::M0,
            Tier::F,
            &["wm:run"][..],
        ),
        (
            "wm.decode-check",
            Kind::Run,
            Milestone::M2,
            Tier::F,
            &["wm:run"][..],
        ),
        (
            "wm.dream-vs-referee",
            Kind::Run,
            Milestone::M1,
            Tier::F,
            &["wm:run"][..],
        ),
        (
            "wm.export-audit",
            Kind::Run,
            Milestone::M0,
            Tier::S,
            &["wm:run", "export:report"][..],
        ),
        (
            "wm.head-refine",
            Kind::Run,
            Milestone::M2,
            Tier::F,
            &["wm:run"][..],
        ),
        (
            "wm.infer",
            Kind::Run,
            Milestone::M0,
            Tier::F,
            &["wm:run"][..],
        ),
        (
            "wm.load",
            Kind::Mutate,
            Milestone::M0,
            Tier::S,
            &["wm:write"][..],
        ),
        (
            "wm.probe-latent",
            Kind::Run,
            Milestone::M0,
            Tier::F,
            &["wm:run"][..],
        ),
        (
            "wm.render-set",
            Kind::Run,
            Milestone::M2,
            Tier::F,
            &["wm:run"][..],
        ),
        (
            "wm.rollout",
            Kind::Run,
            Milestone::M6,
            Tier::F,
            &["wm:run"][..],
        ),
    ];
    let rows: Vec<_> = wm_rows().collect();
    assert_eq!(rows.len(), 10, "cluster wm must have exactly 10 rows");
    for (row, (name, kind, milestone, tier, scopes)) in rows.into_iter().zip(expected) {
        assert_eq!(
            (row.name, row.kind, row.first_milestone, row.tier),
            (name, kind, milestone, tier)
        );
        assert_eq!(
            row.capabilities
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>(),
            scopes
        );
        assert_eq!(row.owner, "frob-worldmodel");
        assert!(!row.idempotent);
        assert_eq!(lookup_tool(&row.tool_name()).map(|e| e.name), Some(name));
        if kind == Kind::Run {
            assert_eq!(row.wait.map(|w| w.cli), Some("to-completion"));
        }
        assert!(
            row.examples
                .iter()
                .all(|ex| ex.split_whitespace().any(|t| t == "--key"))
        );
    }
}

#[test]
fn refusal_lists_match_nwm_ref_and_kind_rules() {
    let expected_chapter: BTreeMap<&str, &[u16]> = BTreeMap::from([
        ("wm.load", &[511, 512][..]),
        ("wm.infer", &[511, 512, 513, 514, 515, 517][..]),
        ("wm.audit-physics", &[512, 513, 515][..]),
        ("wm.probe-latent", &[512, 513, 515][..]),
        ("wm.export-audit", &[512, 518][..]),
        ("wm.rollout", &[512, 513, 514, 515, 517][..]),
        ("wm.dream-vs-referee", &[512, 513, 514, 515][..]),
        ("wm.decode-check", &[512, 513, 515, 516][..]),
        ("wm.head-refine", &[512, 513, 515][..]),
        ("wm.render-set", &[519][..]),
    ]);
    let registry = embedded_registry().unwrap();
    for row in wm_rows() {
        for (kind, id) in [("in", row.input_schema), ("out", row.output_schema)] {
            assert_eq!(id.as_str(), format!("frob.{}.{kind}/1", row.name));
            let doc = Tree::parse(lookup_schema(id.as_str()).unwrap().as_bytes()).unwrap();
            let example = &doc.get("examples").and_then(Tree::as_array).unwrap()[0];
            Schema::compile(doc.clone())
                .unwrap()
                .validate(example)
                .unwrap();
        }
        let chapter_codes: Vec<u16> = row.refusals.iter().map(|c| c.number()).collect();
        assert_eq!(
            chapter_codes.as_slice(),
            expected_chapter[row.name],
            "chapter refusal set mismatch for {}",
            row.name
        );
        let raw = lookup_schema(row.input_schema.as_str()).unwrap();
        let codes = row.all_refusals_with(raw, registry);
        for &ch in expected_chapter[row.name] {
            assert!(
                codes.iter().any(|c| c.code == ch),
                "{} missing chapter refusal {ch}",
                row.name
            );
        }
        // Kind-appended surface codes: every wm verb is mutate/run, so 802 and 805 are present.
        assert!(
            codes.iter().any(|c| c.code == 802),
            "{} missing kind-appended 802",
            row.name
        );
        assert!(
            codes
                .iter()
                .all(|c| c.typed().and_then(|code| registry.row(code)).is_some())
        );
    }
}

#[test]
fn mcp_names_one_to_one_and_task_clusters_bounded() {
    let mut tools = BTreeSet::new();
    let mut tc_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in wm_rows() {
        let tool = row.tool_name();
        assert!(tool.starts_with("wm_"), "unexpected tool name {tool}");
        assert!(tools.insert(tool));
        for &tc in row.task_clusters {
            *tc_counts.entry(tc).or_insert(0) += 1;
        }
    }
    assert_eq!(tools.len(), 10);
    for (tc, count) in tc_counts {
        assert!(
            count <= MAX_TOOLS_PER_TASK_CLUSTER,
            "task cluster `{tc}` has {count} > {MAX_TOOLS_PER_TASK_CLUSTER} tools"
        );
    }
}

#[test]
fn run_rows_have_six_common_properties_and_wait_bounds() {
    let registry = embedded_registry().unwrap();
    let mut run_count = 0usize;
    let mut mutate_count = 0usize;
    for row in wm_rows() {
        let raw = lookup_schema(row.input_schema.as_str()).unwrap();
        let derived = row.input_schema_with_common_fields_json(raw).unwrap();
        let doc = Tree::parse(derived.as_bytes()).unwrap();
        let props = doc.get("properties").unwrap();
        match row.kind {
            Kind::Run => {
                run_count += 1;
                let wait = row.wait.expect("run row must declare wait defaults");
                assert_eq!(wait.cli, "to-completion");
                assert_eq!(wait.mcp_ms, 5_000);
                assert_eq!(wait.mcp_max_ms, 30_000);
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
                let mut bad = Tree::parse(raw.as_bytes())
                    .unwrap()
                    .get("examples")
                    .and_then(Tree::as_array)
                    .unwrap()[0]
                    .clone();
                if let Tree::Obj(ref mut members) = bad {
                    members.push(("sync_wait_ms".into(), Tree::Num("30001".into())));
                }
                assert!(
                    schema.validate(&bad).is_err(),
                    "{} must reject sync_wait_ms=30001",
                    row.name
                );
                let input_schema =
                    frob_verbs::dispatch::InputSchema::compile_for(row, &derived, registry)
                        .unwrap();
                let mut schemas = BTreeMap::new();
                schemas.insert(row.name.to_owned(), input_schema);
                let pipeline =
                    frob_verbs::dispatch::Pipeline::new(VERBS.to_vec(), schemas, registry.clone());
                let req = frob_verbs::dispatch::Request::new(row.name, bad);
                let refusal = pipeline
                    .validate_request(&req)
                    .unwrap()
                    .expect_err("sync_wait_ms=30001 must refuse");
                assert_eq!(refusal.exit().code(), 3);
                assert_eq!(refusal.refusal_code(), Some("FROB-REF-802"));
            }
            Kind::Mutate => {
                mutate_count += 1;
                assert!(
                    props.get("idempotency_key").is_some(),
                    "{} missing idempotency_key",
                    row.name
                );
            }
            other => panic!("unexpected kind {other:?} for {}", row.name),
        }
    }
    assert_eq!(run_count, 9);
    assert_eq!(mutate_count, 1);
}

#[test]
fn examples_parse_against_generated_cli() {
    let mut parsed_rows = 0usize;
    for row in wm_rows() {
        parsed_rows += 1;
        let raw_str = lookup_schema(row.input_schema.as_str()).unwrap();
        let raw_doc = Tree::parse(raw_str.as_bytes()).unwrap();
        let merged_str = row.input_schema_with_common_fields_json(raw_str).unwrap();
        let merged_schema = Schema::compile(Tree::parse(merged_str.as_bytes()).unwrap()).unwrap();
        let common = row.common_properties();
        let verb_leaf = row.name.strip_prefix("wm.").unwrap();

        assert!(!row.examples.is_empty(), "{} has no examples", row.name);
        for example in row.examples {
            let tokens: Vec<String> = example.split_whitespace().map(str::to_owned).collect();
            assert!(
                tokens.len() >= 3
                    && tokens[0] == "frob"
                    && tokens[1] == "wm"
                    && tokens[2] == verb_leaf,
                "unexpected CLI prefix in example `{example}` for {}",
                row.name
            );
            let args: Vec<String> = tokens[3..]
                .iter()
                .filter(|tok| tok.as_str() != "--json")
                .cloned()
                .collect();
            let parsed = parse_arguments(&raw_doc, &common, &args).unwrap_or_else(|(k, reason)| {
                panic!(
                    "failed parsing example `{example}` for {}: {k}: {reason}",
                    row.name
                )
            });
            merged_schema.validate(&parsed).unwrap_or_else(|e| {
                panic!(
                    "example `{example}` failed schema validation for {}: {e:?}",
                    row.name
                )
            });
        }
    }
    assert_eq!(parsed_rows, 10);

    // Also verify wm.probe-latent mode-specific CLI flags for decode, causal (UWM-08), and domain-gap (UWM-09).
    let probe_row = lookup("wm.probe-latent").unwrap();
    let probe_raw = lookup_schema(probe_row.input_schema.as_str()).unwrap();
    let probe_raw_doc = Tree::parse(probe_raw.as_bytes()).unwrap();
    let probe_merged = probe_row
        .input_schema_with_common_fields_json(probe_raw)
        .unwrap();
    let probe_schema = Schema::compile(Tree::parse(probe_merged.as_bytes()).unwrap()).unwrap();
    let probe_common = probe_row.common_properties();
    for mode_cmd in [
        "wm:badas3 --mode decode --cache cache.json --targets speed,yaw_rate --protocol docs/pilots/PILOT-WMPROBE-01.md --split-by drive --controls random-init,baselines,metamorphic --key wmp-d",
        "wm:badas3 --mode causal --probe probe.json --cache cache.json --targets speed --tap encoder.layer.39 --methods leace,interchange --random-controls 50 --protocol docs/pilots/PILOT-WMCAUSAL-01.md --key wmp-c",
        "wm:badas3 --mode domain-gap --real real.json --render render.json --targets speed,yaw_rate --strata clear,rain --heads speed_mps,risk_prob --protocol docs/pilots/PILOT-WMDG-01.md --key wmp-g",
    ] {
        let args: Vec<String> = mode_cmd.split_whitespace().map(str::to_owned).collect();
        let parsed = parse_arguments(&probe_raw_doc, &probe_common, &args)
            .unwrap_or_else(|(k, r)| panic!("failed parsing `{mode_cmd}`: {k}: {r}"));
        probe_schema
            .validate(&parsed)
            .unwrap_or_else(|e| panic!("mode command `{mode_cmd}` failed schema: {e:?}"));
    }
}

#[cfg(feature = "handlers")]
#[test]
fn live_wm_audit_physics_export_and_518_privacy_gate() {
    use std::fs;
    use std::path::PathBuf;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;

    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let suite_path = repo_root.join("fixtures/wm/nexar_12_scenarios/suite.toml");

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for name in [
        "wm.audit-physics",
        "wm.export-audit",
        "wm.rollout",
        "wm.render-set",
        "wm.dream-vs-referee",
        "wm.decode-check",
        "wm.head-refine",
        "wm.probe-latent",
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

    // 1. Live wm.audit-physics across all 12 Euro NCAP/split-mu scenarios!
    let env_audit = exec(
        "wm.audit-physics",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "clips".into(),
                Tree::Str(suite_path.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wma-test-1".into())),
        ]),
    );
    assert_eq!(
        env_audit.exit().code(),
        0,
        "wm.audit-physics failed: {}",
        env_audit.as_str()
    );
    assert!(env_audit.as_str().contains("\"scenario_count\":12"));

    // 2. Live wm.export-audit blocks private-derived-tensor with FROB-REF-518 (exit 3).
    let tmp = std::env::temp_dir().join(format!("frob_verbs_wm_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp);
    let leak_in = tmp.join("private_derived_leak.json");
    let out_dir = tmp.join("audit_out");
    fs::write(
        &leak_in,
        br#"{"dataset_scope":"private:dashcam","contains_raw_frames":false,"contains_derived_tensors":true,"metadata":{"weather":"rain"}}"#,
    )
    .unwrap();
    let env_leak = exec(
        "wm.export-audit",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "audit".into(),
                Tree::Str(leak_in.to_string_lossy().into_owned()),
            ),
            (
                "out".into(),
                Tree::Str(out_dir.to_string_lossy().into_owned()),
            ),
            ("redact_private".into(), Tree::Bool(true)),
            ("idempotency_key".into(), Tree::Str("wme-leak-1".into())),
        ]),
    );
    assert_eq!(env_leak.exit().code(), 3);
    assert_eq!(env_leak.refusal_code(), Some("FROB-REF-518"));
    assert!(env_leak.as_str().contains("private-derived-tensor"));

    // 3. Live UWM-03/10 wm.rollout: ordinary call without UWM-10 registered RGB camera refuses
    // FROB-REF-724 (exit 5), while explicit diagnostic-pooled mode exercises the SafeTensors
    // Ackermann head + safety shield with honest no-claim provenance.
    use frob_verbs::handlers::{WmRolloutEnvOverrides, with_wm_rollout_env_overrides};
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};
    let head_path = tmp.join("ackermann_head.safetensors");
    let mut ht = BTreeMap::new();
    ht.insert(
        "head.weight".to_owned(),
        TensorData::from_f64(vec![3, 4], &[2.0; 12], TensorDtype::F64).unwrap(),
    );
    let head_arch = SafeTensorsArchive {
        metadata: BTreeMap::new(),
        tensors: ht,
    };
    fs::write(&head_path, head_arch.encode_canonical().unwrap()).unwrap();
    let env_rollout_default = with_wm_rollout_env_overrides(
        WmRolloutEnvOverrides {
            rollout_backend: Some(None),
            render_backend: Some(None),
            ..Default::default()
        },
        || {
            exec(
                "wm.rollout",
                Tree::Obj(vec![
                    ("model".into(), Tree::Str("nexar-1b".into())),
                    (
                        "head".into(),
                        Tree::Str(head_path.to_string_lossy().into_owned()),
                    ),
                    ("design".into(), Tree::Str("ackermann-a".into())),
                    ("ticks".into(), Tree::Num("12".into())),
                    (
                        "idempotency_key".into(),
                        Tree::Str("wmr-test-unavail-1".into()),
                    ),
                ]),
            )
        },
    );
    assert_eq!(env_rollout_default.exit().code(), 5);
    assert_eq!(env_rollout_default.refusal_code(), Some("FROB-REF-724"));
    assert!(env_rollout_default.tree().get("result").is_none());

    let env_rollout = with_wm_rollout_env_overrides(
        WmRolloutEnvOverrides {
            rollout_backend: Some(Some("diagnostic-pooled".to_owned())),
            render_backend: Some(None),
            ..Default::default()
        },
        || {
            exec(
                "wm.rollout",
                Tree::Obj(vec![
                    ("model".into(), Tree::Str("nexar-1b".into())),
                    (
                        "head".into(),
                        Tree::Str(head_path.to_string_lossy().into_owned()),
                    ),
                    ("design".into(), Tree::Str("ackermann-a".into())),
                    ("ticks".into(), Tree::Num("12".into())),
                    ("idempotency_key".into(), Tree::Str("wmr-test-1".into())),
                ]),
            )
        },
    );
    assert_eq!(
        env_rollout.exit().code(),
        0,
        "wm.rollout failed: {}",
        env_rollout.as_str()
    );
    assert!(env_rollout.as_str().contains("\"ticks_completed\":12"));
    assert_eq!(
        env_rollout
            .tree()
            .get("result")
            .and_then(|r| r.get("inference_backend"))
            .and_then(Tree::as_str),
        Some("diagnostic-pooled-none")
    );
    assert_eq!(
        env_rollout
            .tree()
            .get("result")
            .and_then(|r| r.get("diagnostic_mode"))
            .and_then(Tree::as_bool),
        Some(true)
    );

    // 4. Live UWM-03 wm.dream-vs-referee trust horizon.
    let clips_path = tmp.join("dream_clips.json");
    let mut ref_pts = Vec::new();
    let mut cand_pts = Vec::new();
    for i in 0..=30 {
        let t = i as f64 * 0.1;
        ref_pts.push(format!("[{:.3},0.0,{:.3}]", 10.0 * t, t));
        cand_pts.push(format!("[{:.3},{:.4},{:.3}]", 10.0 * t, 0.2 * t * t, t));
    }
    fs::write(
        &clips_path,
        format!(
            r#"{{"mu":0.85,"referee":[{}],"candidates":[{{"probability":1.0,"waypoints":[{}]}}]}}"#,
            ref_pts.join(","),
            cand_pts.join(",")
        ),
    )
    .unwrap();
    let env_dream = exec(
        "wm.dream-vs-referee",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "clips".into(),
                Tree::Str(clips_path.to_string_lossy().into_owned()),
            ),
            ("horizons".into(), Tree::Str("0.5,2.0,3.0".into())),
            ("tol_m".into(), Tree::Str("1.0".into())),
            ("idempotency_key".into(), Tree::Str("wmd-test-1".into())),
        ]),
    );
    assert_eq!(
        env_dream.exit().code(),
        0,
        "wm.dream-vs-referee failed: {}",
        env_dream.as_str()
    );
    let h_star = env_dream
        .tree()
        .get("result")
        .and_then(|r| r.get("trust_horizon_s"))
        .and_then(Tree::as_f64)
        .unwrap();
    assert!((h_star - 2.0).abs() < 1e-9, "expected h*=2.0, got {h_star}");

    // 5. Live UWM-04 wm.decode-check: refuses encoder-only with FROB-REF-516, accepts valid decoder.
    let clip_dec = tmp.join("dec_clip.json");
    let pert_no_dec = tmp.join("pert_no_dec.json");
    let pert_ok = tmp.join("pert_ok.json");
    fs::write(&clip_dec, br#"{"base_decoded":[0.5,0.5,0.5]}"#).unwrap();
    fs::write(
        &pert_no_dec,
        br#"{"has_video_decoder":false,"cosmetic_decoded":[0.5,0.5,0.5],"causal_decoded":[0.9,0.1,0.8]}"#,
    )
    .unwrap();
    fs::write(
        &pert_ok,
        br#"{"has_video_decoder":true,"cosmetic_decoded":[0.51,0.49,0.5],"causal_decoded":[0.9,0.1,0.8]}"#,
    )
    .unwrap();
    let env_516 = exec(
        "wm.decode-check",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "clip".into(),
                Tree::Str(clip_dec.to_string_lossy().into_owned()),
            ),
            (
                "perturbations".into(),
                Tree::Str(pert_no_dec.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmdc-516".into())),
        ]),
    );
    assert_eq!(env_516.exit().code(), 3);
    assert_eq!(env_516.refusal_code(), Some("FROB-REF-516"));

    let env_dec_ok = exec(
        "wm.decode-check",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "clip".into(),
                Tree::Str(clip_dec.to_string_lossy().into_owned()),
            ),
            (
                "perturbations".into(),
                Tree::Str(pert_ok.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmdc-ok".into())),
        ]),
    );
    assert_eq!(env_dec_ok.exit().code(), 0, "got: {}", env_dec_ok.as_str());
    assert!(env_dec_ok.as_str().contains("\"cosmetic_invariant\":true"));

    // 6. Live UWM-04 wm.head-refine (Nexar World Model <-> frob-weights WSP closed loop).
    let refine_spec = tmp.join("head_refine.json");
    let refined_out = tmp.join("head_refined.safetensors");
    fs::write(
        &refine_spec,
        format!(
            r#"{{"target_tensor":"head.weight","delta_z":[0.0,0.0,0.0,2.0],"delta_action":[-0.3,0.4,0.1],"nominal_anchors":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0]],"out":"{}"}}"#,
            refined_out.display()
        ),
    )
    .unwrap();
    let env_ref = exec(
        "wm.head-refine",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "head".into(),
                Tree::Str(head_path.to_string_lossy().into_owned()),
            ),
            (
                "suite".into(),
                Tree::Str(refine_spec.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmhr-1".into())),
        ]),
    );
    assert_eq!(env_ref.exit().code(), 0, "got: {}", env_ref.as_str());
    assert!(refined_out.is_file());

    // 7. Live UWM-08 & UWM-09 wm.probe-latent modes `causal` (LEACE) and `domain-gap` (MMD^2).
    let causal_path = tmp.join("causal_probe.json");
    let mut l_rows = Vec::new();
    let mut t_rows = Vec::new();
    for i in 0..24 {
        let v = -3.0 + 6.0 * (i as f64 / 23.0);
        let n1 = ((i * 7) % 11) as f64 * 0.03 - 0.15;
        let n2 = ((i * 13) % 17) as f64 * 0.05 - 0.4;
        l_rows.push(format!(
            "[{:.4},{:.4},{:.4},{:.4}]",
            0.9 * v + n1,
            -0.3 * v,
            n2,
            n1 - n2
        ));
        t_rows.push(format!("{v:.4}"));
    }
    fs::write(
        &causal_path,
        format!(
            r#"{{"latents":[{}],"targets":[{}],"head_weights":[-0.5,0.2,0.0,0.0],"target_slope":-0.5,"slope_tolerance":0.15}}"#,
            l_rows.join(","),
            t_rows.join(",")
        ),
    )
    .unwrap();
    let env_causal = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            ("mode".into(), Tree::Str("causal".into())),
            (
                "cache".into(),
                Tree::Str(causal_path.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmp-causal".into())),
        ]),
    );
    assert_eq!(env_causal.exit().code(), 0, "got: {}", env_causal.as_str());
    assert!(env_causal.as_str().contains("\"causal_verdict_pass\":true"));

    let dg_path = tmp.join("domain_gap.json");
    fs::write(
        &dg_path,
        r#"{
            "real_latents":[[0.0,0.0],[0.1,0.2],[-0.1,0.1],[0.2,-0.1],[0.0,0.1],[-0.2,0.0],[0.1,-0.2],[-0.1,-0.1]],
            "render_latents":[[0.05,0.02],[0.12,0.18],[-0.08,0.09],[0.18,-0.07],[0.02,0.08],[-0.15,0.03],[0.09,-0.18],[-0.09,-0.08]],
            "ranking_real":[1.0,2.0,3.0,4.0,5.0,6.0,7.0,8.0],
            "ranking_render":[1.0,2.0,4.0,3.0,5.0,6.0,7.0,8.0]
        }"#,
    )
    .unwrap();
    let env_dg = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            ("mode".into(), Tree::Str("domain-gap".into())),
            (
                "cache".into(),
                Tree::Str(dg_path.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmp-dg".into())),
        ]),
    );
    assert_eq!(env_dg.exit().code(), 0, "got: {}", env_dg.as_str());
    assert!(
        env_dg
            .as_str()
            .contains("\"gate_scope\":\"in-support-only\"")
    );
    assert!(env_dg.as_str().contains("\"passed\":true"));
}

#[cfg(feature = "handlers")]
#[test]
fn live_wm_export_blocks_non_string_pii_wires_probe_and_renderset_validates_pair() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for name in ["wm.export-audit", "wm.render-set"] {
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

    let tmp = std::env::temp_dir().join(format!("frob_verbs_wm_reg_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp);

    // 1. Non-string metadata value in unredacted private:* export triggers FROB-REF-518 (never dropped).
    let nested_pii = tmp.join("nested_pii.json");
    let out_pii = tmp.join("out_pii");
    fs::write(
        &nested_pii,
        br#"{"dataset_scope":"private:dashcam","metadata":{"gps":{"lat":37.77,"lon":-122.41}}}"#,
    )
    .unwrap();
    let env_pii = exec(
        "wm.export-audit",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "audit".into(),
                Tree::Str(nested_pii.to_string_lossy().into_owned()),
            ),
            (
                "out".into(),
                Tree::Str(out_pii.to_string_lossy().into_owned()),
            ),
            ("redact_private".into(), Tree::Bool(false)),
            ("idempotency_key".into(), Tree::Str("wme-pii-1".into())),
        ]),
    );
    assert_eq!(env_pii.exit().code(), 3, "got: {}", env_pii.as_str());
    assert_eq!(env_pii.refusal_code(), Some("FROB-REF-518"));

    // 2. --probe wires probe reports into exported audit.json.
    let clean_in = tmp.join("clean_audit.json");
    let probe_in = tmp.join("probe_reports.json");
    let out_clean = tmp.join("out_clean");
    fs::write(
        &clean_in,
        br#"{"dataset_scope":"synthetic","metadata":{"weather":"clear"}}"#,
    )
    .unwrap();
    fs::write(
        &probe_in,
        br#"{"reports":[{"layer":"blocks.11","variable":"speed","unit":"m/s","held_out_r2":0.91,"held_out_rmse":0.4,"shuffled_control_r2":0.01,"best_alpha":1.0,"train_clips":12,"test_clips":4}]}"#,
    )
    .unwrap();
    let env_clean = exec(
        "wm.export-audit",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "audit".into(),
                Tree::Str(clean_in.to_string_lossy().into_owned()),
            ),
            (
                "probe".into(),
                Tree::Str(probe_in.to_string_lossy().into_owned()),
            ),
            (
                "out".into(),
                Tree::Str(out_clean.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wme-probe-1".into())),
        ]),
    );
    assert_eq!(
        env_clean.exit().code(),
        0,
        "export with --probe failed: {}",
        env_clean.as_str()
    );
    let exported_json = fs::read_to_string(out_clean.join("audit.json")).unwrap();
    assert!(exported_json.contains("\"layer\":\"blocks.11\""));
    assert!(exported_json.contains("\"held_out_r2\":0.910000"));

    // 3. Malformed 1-element pair_base_digests in wm.render-set refuses FROB-REF-802 instead of skipping check 6.
    let bad_rs = tmp.join("bad_pair_rs.json");
    fs::write(
        &bad_rs,
        br#"{"plan_frame_count":1,"frames":[{"frame_index":0,"timestamp_ms":0,"frame_digest_hex":"aa"}],"identity":{"browser":"chromium","gpu_vendor":"m5","shader_hash":"bb","seed":1,"same_host":true},"assets":[],"declared_set_digest_hex":"deadbeef","pair_base_digests":["only_one"]}"#,
    )
    .unwrap();
    let env_rs = exec(
        "wm.render-set",
        Tree::Obj(vec![
            ("mode".into(), Tree::Str("check".into())),
            (
                "set".into(),
                Tree::Str(bad_rs.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmrs-bad-1".into())),
        ]),
    );
    assert_eq!(env_rs.exit().code(), 3, "got: {}", env_rs.as_str());
    assert_eq!(env_rs.refusal_code(), Some("FROB-REF-802"));
}

#[cfg(feature = "handlers")]
#[test]
fn live_wm_head_refine_blocks_pascalcase_backbone_under_kill_and_dream_refuses_empty_horizons() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for name in ["wm.head-refine", "wm.dream-vs-referee"] {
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

    let tmp = std::env::temp_dir().join(format!("frob_verbs_wm_wave_e_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp);
    let head_path = tmp.join("head.safetensors");
    let mut ht = BTreeMap::new();
    ht.insert(
        "head.weight".to_owned(),
        TensorData::from_f64(vec![3, 4], &[0.5; 12], TensorDtype::F64).unwrap(),
    );
    let head_arch = SafeTensorsArchive {
        metadata: BTreeMap::new(),
        tensors: ht,
    };
    fs::write(&head_path, head_arch.encode_canonical().unwrap()).unwrap();

    // 1. PascalCase "Backbone" under kill_wsp_brick_active=true MUST trigger refusal (never bypass to ActionHead).
    let kill_spec = tmp.join("backbone_kill.json");
    fs::write(
        &kill_spec,
        br#"{"target_tensor":"head.weight","target_scope":"Backbone","kill_wsp_brick_active":true,"delta_z":[0.0,0.0,0.0,2.0],"delta_action":[-0.3,0.4,0.1]}"#,
    )
    .unwrap();
    let env_kill = exec(
        "wm.head-refine",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "head".into(),
                Tree::Str(head_path.to_string_lossy().into_owned()),
            ),
            (
                "suite".into(),
                Tree::Str(kill_spec.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmhr-kill-1".into())),
        ]),
    );
    assert_eq!(env_kill.exit().code(), 3, "got: {}", env_kill.as_str());
    assert!(
        env_kill.as_str().contains("FROB-REF-510"),
        "expected FROB-REF-510 kill refusal in detail, got: {}",
        env_kill.as_str()
    );

    // 2. Empty horizons string in wm.dream-vs-referee refuses FROB-REF-802.
    let clips_path = tmp.join("empty_h.json");
    fs::write(
        &clips_path,
        br#"{"mu":0.85,"referee":[[0.0,0.0,0.0],[10.0,0.0,1.0]],"candidates":[{"probability":1.0,"waypoints":[[0.0,0.0,0.0],[10.0,0.0,1.0]]}]}"#,
    )
    .unwrap();
    let env_h = exec(
        "wm.dream-vs-referee",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "clips".into(),
                Tree::Str(clips_path.to_string_lossy().into_owned()),
            ),
            ("horizons".into(), Tree::Str(" , ".into())),
            ("idempotency_key".into(), Tree::Str("wmd-empty-h".into())),
        ]),
    );
    assert_eq!(env_h.exit().code(), 3, "got: {}", env_h.as_str());
    assert_eq!(env_h.refusal_code(), Some("FROB-REF-802"));
}

#[cfg(feature = "handlers")]
#[test]
fn wm_audit_hardening_split_by_nested_auth_t1_and_manifest_decode_check() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::handler_table;
    use frob_verbs::registry::lookup;

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for name in ["wm.probe-latent", "wm.export-audit", "wm.decode-check"] {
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

    let tmp = std::env::temp_dir().join(format!("frob_verbs_wm_hardening_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp);

    // 1. wm.probe-latent --split-by drive MUST refuse samples omitting `drive_id` (FROB-REF-512),
    // never silently downgrading to clip split!
    let no_drive_path = tmp.join("no_drive.json");
    fs::write(
        &no_drive_path,
        br#"{"samples":[
            {"clip_id":"c0","latent":[1.0,0.0],"target":1.0},
            {"clip_id":"c1","latent":[2.0,0.0],"target":2.0},
            {"clip_id":"c2","latent":[3.0,0.0],"target":3.0},
            {"clip_id":"c3","latent":[4.0,0.0],"target":4.0}
        ]}"#,
    )
    .unwrap();
    let env_nodrive = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            ("mode".into(), Tree::Str("decode".into())),
            (
                "cache".into(),
                Tree::Str(no_drive_path.to_string_lossy().into_owned()),
            ),
            ("split_by".into(), Tree::Str("drive".into())),
            ("idempotency_key".into(), Tree::Str("wm-nodrive-1".into())),
        ]),
    );
    assert_eq!(env_nodrive.refusal_code(), Some("FROB-REF-512"));

    // 2. wm.export-audit MUST catch nested `authorization.execution_authorized=true` (FROB-REF-512)
    // and reject non-string `controls` values on private scope (FROB-REF-518), while forwarding
    // `linked_patch_ids` and `yaw_t1_report` on valid exports.
    let nested_auth_path = tmp.join("nested_auth.json");
    fs::write(
        &nested_auth_path,
        br#"{"dataset_scope":"synthetic","authorization":{"execution_authorized":true}}"#,
    )
    .unwrap();
    let env_nauth = exec(
        "wm.export-audit",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "audit".into(),
                Tree::Str(nested_auth_path.to_string_lossy().into_owned()),
            ),
            (
                "out".into(),
                Tree::Str(tmp.join("out_nauth").to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wm-nauth-1".into())),
        ]),
    );
    assert_eq!(env_nauth.refusal_code(), Some("FROB-REF-512"));

    let bad_ctrl_path = tmp.join("bad_ctrl.json");
    fs::write(
        &bad_ctrl_path,
        br#"{"dataset_scope":"private:acme","controls":{"raw_vec":[1.0,2.0]}}"#,
    )
    .unwrap();
    let env_bctrl = exec(
        "wm.export-audit",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "audit".into(),
                Tree::Str(bad_ctrl_path.to_string_lossy().into_owned()),
            ),
            (
                "out".into(),
                Tree::Str(tmp.join("out_bctrl").to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wm-bctrl-1".into())),
        ]),
    );
    assert_eq!(env_bctrl.refusal_code(), Some("FROB-REF-518"));

    let full_audit_path = tmp.join("full_audit.json");
    fs::write(
        &full_audit_path,
        br#"{"dataset_scope":"synthetic","linked_patch_ids":["wp:aaaa"],"yaw_t1_report":{"layer":"encoder.layer.39","yaw_delta_deg":5.0,"normalized_residual":0.03,"verdict":"Promote"}}"#,
    )
    .unwrap();
    let full_out = tmp.join("out_full");
    let env_full = exec(
        "wm.export-audit",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            (
                "audit".into(),
                Tree::Str(full_audit_path.to_string_lossy().into_owned()),
            ),
            (
                "out".into(),
                Tree::Str(full_out.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wm-full-1".into())),
        ]),
    );
    assert_eq!(env_full.exit().code(), 0, "got: {}", env_full.as_str());
    let exported_json = fs::read_to_string(full_out.join("audit.json")).unwrap();
    let exported_md = fs::read_to_string(full_out.join("REPORT.md")).unwrap();
    assert!(exported_json.contains("\"wp:aaaa\""));
    assert!(exported_json.contains("\"Promote\""));
    assert!(exported_md.contains("Tail Hypothesis T1"));

    // 3. wm.decode-check MUST consult model/model_manifest.toml when `model` is a bundle directory
    // and refuse encoder-only bundles (`has_video_decoder = false`) with FROB-REF-516.
    let enc_dir = tmp.join("enc_only_bundle");
    fs::create_dir_all(&enc_dir).unwrap();
    fs::write(
        enc_dir.join("model_manifest.toml"),
        concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"badas3-enc-only\"\n",
            "[decoder]\n",
            "has_video_decoder = false\n",
            "[licence]\n",
            "license_id = \"Apache-2.0\"\n",
            "[authorization]\n",
            "execution_authorized = false\n",
            "hardware_safety_signoff = false\n",
            "sim_to_real_certified = false\n",
            "[source]\n",
            "\"decoder.has_video_decoder\" = \"config.json\"\n",
            "\"licence.license_id\" = \"LICENSE\"\n",
        ),
    )
    .unwrap();
    let dc_clip = tmp.join("dc_clip.json");
    let dc_pert = tmp.join("dc_pert.json");
    fs::write(&dc_clip, br#"{"base_decoded":[0.5,0.5]}"#).unwrap();
    fs::write(
        &dc_pert,
        br#"{"cosmetic_decoded":[0.5,0.5],"causal_decoded":[1.0,0.0]}"#,
    )
    .unwrap();
    let env_dc = exec(
        "wm.decode-check",
        Tree::Obj(vec![
            (
                "model".into(),
                Tree::Str(enc_dir.to_string_lossy().into_owned()),
            ),
            (
                "clip".into(),
                Tree::Str(dc_clip.to_string_lossy().into_owned()),
            ),
            (
                "perturbations".into(),
                Tree::Str(dc_pert.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wm-dc-enc-1".into())),
        ]),
    );
    assert_eq!(env_dc.refusal_code(), Some("FROB-REF-516"));
}

#[cfg(feature = "handlers")]
fn probe_runner() -> impl Fn(&str, Tree) -> frob_verbs::dispatch::WireEnvelope {
    wm_runner(&["wm.infer", "wm.probe-latent", "wm.dream-vs-referee"])
}

#[cfg(feature = "handlers")]
fn wm_runner(names: &'static [&str]) -> impl Fn(&str, Tree) -> frob_verbs::dispatch::WireEnvelope {
    use frob_verbs::dispatch::{Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request};
    use frob_verbs::handlers::handler_table;

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for &name in names {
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

    move |verb: &str, args: Tree| {
        let stream = runner.submit(&cx, &Request::new(verb, args)).unwrap();
        let (progress, envelope) = stream.into_parts().expect("terminal WM envelope");
        assert!(
            progress.is_empty(),
            "{verb} emitted unexpected progress: {progress:?}"
        );
        envelope
    }
}

#[cfg(feature = "handlers")]
fn causal_inputs(tmp: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    use std::fs;

    let causal_cache = tmp.join("causal_cache.json");
    let mut lat_rows = Vec::new();
    let mut tgt_vals = Vec::new();
    for i in 0..32 {
        let v = -4.0 + 8.0 * (i as f64 / 31.0);
        let n1 = ((i * 7) % 11) as f64 * 0.01;
        let n2 = ((i * 13) % 17) as f64 * 0.01;
        lat_rows.push(format!("[{},{},{n1},{n2}]", 0.8 * v + n1, -0.4 * v + n2));
        tgt_vals.push(format!("{v}"));
    }
    fs::write(
        &causal_cache,
        format!(
            r#"{{"latents":[{}],"targets":[{}]}}"#,
            lat_rows.join(","),
            tgt_vals.join(",")
        ),
    )
    .unwrap();
    let probe_file = tmp.join("fitted_probe.json");
    fs::write(
        &probe_file,
        br#"{"layer":"encoder.layer.39","weights":[-0.5,0.25,0.0,0.0],"intercept":0.0}"#,
    )
    .unwrap();
    (causal_cache, probe_file)
}

#[cfg(feature = "handlers")]
#[test]
fn dream_scoring_reports_aligned_velocity_errors_and_missing_coverage() {
    use std::fs;

    let dir = scratch_meter_store().with_extension("grids");
    fs::create_dir_all(&dir).unwrap();
    let clips = dir.join("paths.json");
    fs::write(
        &clips,
        br#"{
        "referee":[[0,0,0],[10,0,1],[20,0,2]],
        "candidates":[
            {"probability":0.25,"waypoints":[[0,0,0],[5,0,0.5],[10,0,1],[15,0,1.5],[20,0,2]]},
            {"probability":0.75,"waypoints":[[0,0,0],[0,6,1],[0,12,2]]}
        ]
    }"#,
    )
    .unwrap();
    let env = probe_runner()(
        "wm.dream-vs-referee",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3-test".into())),
            (
                "clips".into(),
                Tree::Str(clips.to_string_lossy().into_owned()),
            ),
            ("horizons".into(), Tree::Str("0.5,1.5,2,3".into())),
            ("idempotency_key".into(), Tree::Str("grids".into())),
        ]),
    );
    assert_eq!(env.exit().code(), 0, "{}", env.as_str());
    let body = env.tree();
    let result = body.get("result").unwrap();
    assert_eq!(
        result.get("trust_horizon_s").and_then(Tree::as_f64),
        Some(2.0)
    );
    assert_eq!(
        result.get("execution_authorized").and_then(Tree::as_bool),
        Some(false)
    );
    let metrics = result.get("per_horizon").and_then(Tree::as_array).unwrap();
    assert_eq!(metrics.len(), 4);
    assert_eq!(
        metrics[0].get("status").and_then(Tree::as_str),
        Some("label-limited")
    );
    let h = &metrics[1];
    assert_eq!(
        h.get("interpolation").and_then(Tree::as_str),
        Some("linear")
    );
    for field in [
        "ade_m",
        "best_of_k_fde_m",
        "heading_error_rad",
        "speed_error_mps",
    ] {
        assert_eq!(h.get(field).and_then(Tree::as_f64), Some(0.0), "{field}");
    }
    assert_eq!(
        h.get("expected_speed_error_mps").and_then(Tree::as_f64),
        Some(3.0)
    );
    let angle = h
        .get("expected_heading_error_rad")
        .and_then(Tree::as_f64)
        .unwrap();
    assert!((angle - 0.75 * std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert_eq!(
        metrics[3].get("status").and_then(Tree::as_str),
        Some("not-predicted")
    );
    assert!(metrics[3].get("heading_error_rad").is_none());
    assert!(metrics[3].get("expected_speed_error_mps").is_none());
}

#[cfg(feature = "handlers")]
#[test]
fn causal_dose_and_width_refusals_leave_the_key_available_for_a_valid_sweep() {
    use std::fs;

    let exec = probe_runner();
    let dir = scratch_meter_store().with_extension("doses");
    fs::create_dir_all(&dir).unwrap();
    let run = |name: &str, key: &str, methods: &str, data: &str| {
        let cache = dir.join(name);
        fs::write(&cache, data).unwrap();
        exec(
            "wm.probe-latent",
            Tree::Obj(vec![
                ("model".into(), Tree::Str("badas3-test".into())),
                ("mode".into(), Tree::Str("causal".into())),
                (
                    "cache".into(),
                    Tree::Str(cache.to_string_lossy().into_owned()),
                ),
                ("methods".into(), Tree::Str(methods.into())),
                ("idempotency_key".into(), Tree::Str(key.into())),
            ]),
        )
    };
    let key = "wm-repaired-doses";
    let rows =
        r#""latents":[[-2,0],[-1,0],[1,0],[2,0]],"targets":[-2,-1,1,2],"head_weights":[1,0]"#;
    let flat = format!(r#"{{{rows},"deltas":[1,1]}}"#);
    // A single incomplete row checks the size before the fit, even if the
    // numerical library itself would have rejected the missing labels.
    let width = (frob_worldmodel::MAX_ARRAY_BYTES / size_of::<f64>()).isqrt() + 1;
    let wide = format!(r#"{{"latents":[[{}0]]}}"#, "0,".repeat(width - 1));
    for (file, methods, data, pointer) in [
        ("constant.json", "interchange", &flat, "/deltas"),
        ("joint.json", "leace,interchange", &flat, "/deltas"),
        ("wide.json", "leace", &wide, "/latents"),
        ("wide-joint.json", "leace,interchange", &wide, "/latents"),
    ] {
        let refused = run(file, key, methods, data);
        assert_eq!(
            refused.refusal_code(),
            Some("FROB-REF-802"),
            "{}",
            refused.as_str()
        );
        assert_eq!(
            refused
                .tree()
                .get("refusal")
                .and_then(|r| r.get("pointer"))
                .and_then(Tree::as_str),
            Some(pointer),
            "{}",
            refused.as_str()
        );
    }
    let tiny = format!(r#"{{{rows},"deltas":[-1e-9,0,1e-9]}}"#);
    let ok = run("tiny.json", key, "interchange", &tiny);
    assert_eq!(ok.exit().code(), 0, "{}", ok.as_str());
    let causal = ok.tree().get("result").unwrap().get("causal").unwrap();
    let slope = causal.get("observed_slope").and_then(Tree::as_f64).unwrap();
    assert!((slope - 1.0).abs() < 1e-6, "slope={slope}");
    let erasure = run("erasure.json", "wm-ignore-doses", "leace", &flat);
    assert_eq!(erasure.exit().code(), 0, "{}", erasure.as_str());
    let causal = erasure.tree().get("result").unwrap().get("causal").unwrap();
    assert!(causal.get("r2_after_leace").is_some());
    assert!(causal.get("observed_slope").is_none());
}

#[cfg(feature = "handlers")]
#[test]
fn causal_selections_are_checked_before_binding_and_only_report_requested_measurements() {
    use std::{fs, path::Path};

    let exec = probe_runner();
    let tmp = scratch_meter_store().with_extension("inputs");
    fs::create_dir_all(&tmp).unwrap();
    let (cache, probe) = causal_inputs(&tmp);
    let live = tmp.join("live.json");
    fs::write(
        &live,
        br#"{"frames_npy":"absent.npy","edit":{"mode":"add","tap":"encoder.layer.39"}}"#,
    )
    .unwrap();
    let path = |p: &Path| Tree::Str(p.to_string_lossy().into_owned());
    let run = |key: &str, source: &Path, extra: Vec<(&str, Tree)>| {
        let mut args = vec![
            ("model".into(), Tree::Str("badas3-test".into())),
            ("mode".into(), Tree::Str("causal".into())),
            ("cache".into(), path(source)),
            ("idempotency_key".into(), Tree::Str(key.into())),
        ];
        args.extend(extra.into_iter().map(|(k, v)| (k.to_owned(), v)));
        exec("wm.probe-latent", Tree::Obj(args))
    };
    let methods = |s: &str| ("methods", Tree::Str(s.into()));
    let controls = |n: usize| ("random_controls", Tree::Num(n.to_string()));
    let fitted = || ("probe", path(&probe));
    let key = "wm-causal-corrected";
    for (source, options, pointer) in [
        (&cache, vec![fitted(), methods("leacce")], "/methods"),
        (&cache, vec![fitted(), methods("leace,add")], "/methods"),
        (&cache, vec![fitted(), methods("leace,leace")], "/methods"),
        (&cache, vec![fitted(), methods("leace,")], "/methods"),
        (&cache, vec![fitted(), methods("   ")], "/methods"),
        (
            &cache,
            vec![fitted(), ("tap", Tree::Str("encoder.layer.9".into()))],
            "/tap",
        ),
        (
            &cache,
            vec![fitted(), ("protocol", path(&tmp.join("absent.md")))],
            "/protocol",
        ),
        (&cache, vec![fitted(), controls(257)], "/random_controls"),
        (
            &cache,
            vec![fitted(), methods("interchange"), controls(1)],
            "/random_controls",
        ),
        (&live, vec![fitted(), methods("erase")], "/methods"),
        (&live, vec![fitted(), methods("add,erase")], "/methods"),
        (
            &live,
            vec![fitted(), methods("add"), controls(17)],
            "/random_controls",
        ),
    ] {
        let refusal = run(key, source, options);
        assert_eq!(
            refusal.refusal_code(),
            Some("FROB-REF-802"),
            "{}",
            refusal.as_str()
        );
        assert_eq!(
            refusal
                .tree()
                .get("refusal")
                .and_then(|f| f.get("pointer"))
                .and_then(Tree::as_str),
            Some(pointer),
            "{}",
            refusal.as_str()
        );
    }
    let malformed = run(key, &cache, vec![fitted(), ("protocol", path(&cache))]);
    assert_eq!(
        malformed.refusal_code(),
        Some("FROB-REF-512"),
        "{}",
        malformed.as_str()
    );

    let protocol =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/pilots/PILOT-WMPROBE-01.md");
    let digest = frob_core::id::hash_blob(&fs::read(&protocol).unwrap()).to_hex();
    let report = |reply: frob_verbs::dispatch::WireEnvelope| {
        assert_eq!(reply.exit().code(), 0, "{}", reply.as_str());
        let result = reply.tree().get("result").unwrap();
        assert_eq!(result.get("execution_authorized"), Some(&Tree::Bool(false)));
        result.get("causal").unwrap().clone()
    };
    let both = report(run(
        key,
        &cache,
        vec![
            fitted(),
            methods("interchange, leace"),
            controls(4),
            ("tap", Tree::Str("encoder.layer.39".into())),
            ("protocol", path(&protocol)),
        ],
    ));
    assert_eq!(
        both.get("tap").and_then(Tree::as_str),
        Some("encoder.layer.39")
    );
    assert_eq!(
        both.get("pilot_id").and_then(Tree::as_str),
        Some("PILOT-WMPROBE-01")
    );
    assert_eq!(
        both.get("protocol_blake3"),
        Some(&Tree::Str(format!("blake3:{digest}")))
    );
    assert_eq!(
        both.get("random_controls_run").and_then(Tree::as_int53),
        Some(4)
    );
    assert_eq!(both.get("causal_verdict_pass"), Some(&Tree::Bool(true)));

    // Erasure needs no fitted head. Both one-method runs must agree with the corresponding
    // joint measurement without presenting the other experiment or a joint verdict.
    let leace = report(run(
        "wm-only-leace",
        &cache,
        vec![methods("leace"), controls(4)],
    ));
    let interchange = report(run(
        "wm-only-interchange",
        &cache,
        vec![fitted(), methods("interchange")],
    ));
    for single in [&leace, &interchange] {
        assert!(single.get("causal_verdict_pass").is_none());
        assert!(single.get("protocol_blake3").is_none());
    }
    for field in [
        "r2_after_leace",
        "r2_after_random_control",
        "causal_specificity_gap",
    ] {
        assert_eq!(leace.get(field).unwrap(), both.get(field).unwrap());
        assert!(interchange.get(field).is_none());
    }
    assert_eq!(
        interchange
            .get("random_controls_run")
            .and_then(Tree::as_int53),
        Some(0)
    );
    assert_eq!(
        interchange.get("observed_slope").unwrap(),
        both.get("observed_slope").unwrap()
    );
    assert!(leace.get("observed_slope").is_none());
}

#[cfg(feature = "handlers")]
#[test]
fn wm_wired_domain_gap_real_render_causal_probe_multi_target_and_infer_init() {
    use std::fs;

    use frob_weights::domain_hash_hex;
    use frob_worldmodel::{NpyArray, NpyDtype};

    let exec = probe_runner();
    let tmp = std::env::temp_dir().join(format!("frob_verbs_wm_wired_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp);

    // 1. wm.probe-latent --mode domain-gap with --real <.npy> and --render <.npy> (no --cache),
    // --strata, --heads, plus optional spatial_token_mmd2 and brier/ece via --cache extras.
    let real_npy = NpyArray::new(
        vec![6, 2],
        NpyDtype::F64,
        vec![
            0.0, 0.0, 0.1, -0.1, -0.1, 0.2, 0.2, 0.1, -0.2, -0.1, 0.05, 0.15,
        ],
    )
    .unwrap()
    .encode_npy()
    .unwrap();
    let render_npy = NpyArray::new(
        vec![6, 2],
        NpyDtype::F64,
        vec![
            0.02, -0.01, 0.11, -0.08, -0.09, 0.18, 0.19, 0.12, -0.18, -0.09, 0.04, 0.14,
        ],
    )
    .unwrap()
    .encode_npy()
    .unwrap();
    let real_path = tmp.join("real_latents.npy");
    let render_path = tmp.join("render_latents.npy");
    fs::write(&real_path, &real_npy).unwrap();
    fs::write(&render_path, &render_npy).unwrap();

    let env_dg_npy = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3-test".into())),
            ("mode".into(), Tree::Str("domain-gap".into())),
            (
                "real".into(),
                Tree::Str(real_path.to_string_lossy().into_owned()),
            ),
            (
                "render".into(),
                Tree::Str(render_path.to_string_lossy().into_owned()),
            ),
            ("strata".into(), Tree::Str("rain".into())),
            ("heads".into(), Tree::Str("speed_mps,risk_prob".into())),
            ("idempotency_key".into(), Tree::Str("wm-dg-npy-1".into())),
        ]),
    );
    assert_eq!(env_dg_npy.exit().code(), 0, "got: {}", env_dg_npy.as_str());
    assert!(env_dg_npy.as_str().contains("\"scene_family\":\"rain\""));
    assert!(env_dg_npy.as_str().contains("\"speed_mps\""));

    let dg_extras_path = tmp.join("dg_extras.json");
    fs::write(
        &dg_extras_path,
        br#"{
            "real_tokens":[[[0.0,0.0],[0.0,0.0]],[[0.1,0.0],[0.1,0.0]],[[0.2,0.0],[0.2,0.0]],[[0.3,0.0],[0.3,0.0]]],
            "render_tokens":[[[2.0,0.0],[-2.0,0.0]],[[2.1,0.0],[-1.9,0.0]],[[2.2,0.0],[-1.8,0.0]],[[2.3,0.0],[-1.7,0.0]]],
            "pred_probs":[0.1,0.2,0.8,0.9],
            "outcomes":[false,false,true,true]
        }"#,
    )
    .unwrap();
    let env_dg_ext = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3-test".into())),
            ("mode".into(), Tree::Str("domain-gap".into())),
            (
                "real".into(),
                Tree::Str(real_path.to_string_lossy().into_owned()),
            ),
            (
                "render".into(),
                Tree::Str(render_path.to_string_lossy().into_owned()),
            ),
            (
                "cache".into(),
                Tree::Str(dg_extras_path.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wm-dg-ext-1".into())),
        ]),
    );
    assert_eq!(env_dg_ext.exit().code(), 0, "got: {}", env_dg_ext.as_str());
    assert!(env_dg_ext.as_str().contains("\"spatial_token_mmd2\""));
    assert!(env_dg_ext.as_str().contains("\"brier_score\""));
    assert!(env_dg_ext.as_str().contains("\"ece\""));

    // One-sided --real without --render must refuse (FROB-REF-802).
    let env_dg_half = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3-test".into())),
            ("mode".into(), Tree::Str("domain-gap".into())),
            (
                "real".into(),
                Tree::Str(real_path.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wm-dg-half-1".into())),
        ]),
    );
    assert_eq!(env_dg_half.refusal_code(), Some("FROB-REF-802"));

    // 2. wm.probe-latent --mode decode multi-target `--targets speed,yaw_rate` returns 2 reports,
    // and synthetic-only target in 2nd position on `public` scope refuses (FROB-REF-512).
    let multi_path = tmp.join("multi_target.json");
    let mut rows = Vec::new();
    for i in 0..12 {
        let v = (i as f64) * 1.5;
        let yr = -0.3 + (i as f64) * 0.05;
        rows.push(format!(
            r#"{{"clip_id":"c{i}","latent":[{v},{yr},0.1],"targets":{{"speed":{v},"yaw_rate":{yr}}}}}"#
        ));
    }
    fs::write(
        &multi_path,
        format!(
            r#"{{"dataset_scope":"public","units":{{"speed":"m/s","yaw_rate":"rad/s"}},"samples":[{}]}}"#,
            rows.join(",")
        ),
    )
    .unwrap();
    let env_multi = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3-test".into())),
            ("mode".into(), Tree::Str("decode".into())),
            (
                "cache".into(),
                Tree::Str(multi_path.to_string_lossy().into_owned()),
            ),
            ("targets".into(), Tree::Str("speed,yaw_rate".into())),
            ("idempotency_key".into(), Tree::Str("wm-multi-1".into())),
        ]),
    );
    assert_eq!(env_multi.exit().code(), 0, "got: {}", env_multi.as_str());
    assert!(env_multi.as_str().contains("\"variable\":\"speed\""));
    assert!(env_multi.as_str().contains("\"variable\":\"yaw_rate\""));
    assert!(env_multi.as_str().contains("\"unit\":\"rad/s\""));

    let env_bad_2nd = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3-test".into())),
            ("mode".into(), Tree::Str("decode".into())),
            (
                "cache".into(),
                Tree::Str(multi_path.to_string_lossy().into_owned()),
            ),
            ("targets".into(), Tree::Str("speed,hidden_mass".into())),
            ("idempotency_key".into(), Tree::Str("wm-bad2-1".into())),
        ]),
    );
    assert_eq!(env_bad_2nd.refusal_code(), Some("FROB-REF-512"));

    // Multi-target request on a scalar-only `target` dataset MUST refuse (FROB-REF-802) instead of
    // silently fitting the same scalar target twice under two different variable names!
    let scalar_only_path = tmp.join("scalar_only.json");
    fs::write(
        &scalar_only_path,
        br#"{"samples":[
            {"clip_id":"c0","latent":[1.0,0.0],"target":1.0},
            {"clip_id":"c1","latent":[2.0,0.0],"target":2.0},
            {"clip_id":"c2","latent":[3.0,0.0],"target":3.0},
            {"clip_id":"c3","latent":[4.0,0.0],"target":4.0}
        ]}"#,
    )
    .unwrap();
    let env_misattr = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3-test".into())),
            ("mode".into(), Tree::Str("decode".into())),
            (
                "cache".into(),
                Tree::Str(scalar_only_path.to_string_lossy().into_owned()),
            ),
            ("targets".into(), Tree::Str("speed,yaw_rate".into())),
            ("idempotency_key".into(), Tree::Str("wm-misattr-1".into())),
        ]),
    );
    assert_eq!(env_misattr.refusal_code(), Some("FROB-REF-802"));

    // 3. wm.probe-latent --mode causal wires --probe, --random-controls, and manifest --tap guard.
    let (causal_cache, probe_file) = causal_inputs(&tmp);

    let env_causal_ok = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3-test".into())),
            ("mode".into(), Tree::Str("causal".into())),
            (
                "cache".into(),
                Tree::Str(causal_cache.to_string_lossy().into_owned()),
            ),
            (
                "probe".into(),
                Tree::Str(probe_file.to_string_lossy().into_owned()),
            ),
            ("random_controls".into(), Tree::Num("4".into())),
            ("idempotency_key".into(), Tree::Str("wm-causal-p-1".into())),
        ]),
    );
    assert_eq!(
        env_causal_ok.exit().code(),
        0,
        "got: {}",
        env_causal_ok.as_str()
    );
    assert!(env_causal_ok.as_str().contains("\"random_controls_run\":4"));
    assert!(
        env_causal_ok
            .as_str()
            .contains("\"causal_verdict_pass\":true")
    );

    // 4. Verified bundle directory: undeclared --tap refuses (FROB-REF-512), and wm.infer
    // --backend track-a refuses init_mode=random when worker.supports_random_init=false (512).
    let bundle_dir = tmp.join("wired_bundle");
    fs::create_dir_all(&bundle_dir).unwrap();
    let w_bytes = b"dummy-weights-payload";
    fs::write(bundle_dir.join("weights.bin"), w_bytes).unwrap();
    let w_hex = domain_hash_hex("frob.wm.file/1", w_bytes);
    fs::write(
        bundle_dir.join("model_license.toml"),
        format!(
            concat!(
                "model_id = \"badas3-wired\"\n",
                "license_id = \"Apache-2.0\"\n",
                "commercial_ok = true\n",
                "redistribution_ok = true\n",
                "source_ref = \"https://example.invalid/badas3\"\n",
                "[files]\n",
                "\"weights.bin\" = \"b3:{}\"\n",
            ),
            w_hex
        ),
    )
    .unwrap();
    fs::write(
        bundle_dir.join("model_manifest.toml"),
        concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"badas3-wired\"\n",
            "latent_dim = 4\n",
            "[input]\n",
            "num_frames = 2\n",
            "fps_num = 8\n",
            "fps_den = 1\n",
            "frame_stride = 1\n",
            "width = 4\n",
            "height = 4\n",
            "resize = \"squash_area\"\n",
            "[[head]]\n",
            "name = \"speed_mps\"\n",
            "kind = \"speed\"\n",
            "output_shape = []\n",
            "unit = \"m/s\"\n",
            "frame = \"ego\"\n",
            "[decoder]\n",
            "has_video_decoder = false\n",
            "[taps]\n",
            "read = [\"encoder.layer.39\"]\n",
            "write = [\"encoder.layer.39\"]\n",
            "[licence]\n",
            "license_id = \"Apache-2.0\"\n",
            "[worker]\n",
            "supports_random_init = false\n",
            "[lineage]\n",
            "backbone_cotrained_with_heads = \"no\"\n",
            "example_clips_in_training = \"no\"\n",
            "[authorization]\n",
            "execution_authorized = false\n",
            "hardware_safety_signoff = false\n",
            "sim_to_real_certified = false\n",
            "[source]\n",
            "\"latent_dim\" = \"test\"\n",
            "\"input.num_frames\" = \"test\"\n",
            "\"input.fps_num\" = \"test\"\n",
            "\"input.fps_den\" = \"test\"\n",
            "\"input.frame_stride\" = \"test\"\n",
            "\"input.width\" = \"test\"\n",
            "\"input.height\" = \"test\"\n",
            "\"input.resize\" = \"test\"\n",
            "\"head.speed_mps\" = \"test\"\n",
            "\"decoder.has_video_decoder\" = \"test\"\n",
            "\"taps.read\" = \"test\"\n",
            "\"taps.write\" = \"test\"\n",
            "\"licence.license_id\" = \"test\"\n",
            "\"worker.supports_random_init\" = \"test\"\n",
            "\"lineage.backbone_cotrained_with_heads\" = \"test\"\n",
            "\"lineage.example_clips_in_training\" = \"test\"\n",
        ),
    )
    .unwrap();

    let env_bad_tap = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            (
                "model".into(),
                Tree::Str(bundle_dir.to_string_lossy().into_owned()),
            ),
            ("mode".into(), Tree::Str("causal".into())),
            (
                "cache".into(),
                Tree::Str(causal_cache.to_string_lossy().into_owned()),
            ),
            ("tap".into(), Tree::Str("encoder.layer.0".into())),
            ("idempotency_key".into(), Tree::Str("wm-badtap-1".into())),
        ]),
    );
    assert_eq!(env_bad_tap.refusal_code(), Some("FROB-REF-512"));

    let frames_npy = NpyArray::new(vec![2, 4], NpyDtype::F64, vec![0.25; 8])
        .unwrap()
        .encode_npy()
        .unwrap();
    let frames_path = tmp.join("clip_frames.npy");
    fs::write(&frames_path, &frames_npy).unwrap();
    let clip_rand_path = tmp.join("clip_rand.json");
    fs::write(
        &clip_rand_path,
        r#"{"clip_id":"c_rand","frames_npy":"clip_frames.npy","init_mode":"random","init_seed":42}"#,
    )
    .unwrap();
    let env_rand_refused = exec(
        "wm.infer",
        Tree::Obj(vec![
            (
                "model".into(),
                Tree::Str(bundle_dir.to_string_lossy().into_owned()),
            ),
            (
                "clip".into(),
                Tree::Str(clip_rand_path.to_string_lossy().into_owned()),
            ),
            ("backend".into(), Tree::Str("track-a".into())),
            ("idempotency_key".into(), Tree::Str("wm-randref-1".into())),
        ]),
    );
    assert_eq!(env_rand_refused.refusal_code(), Some("FROB-REF-512"));

    // Positive wm.infer --backend track-a pretrained round-trip through real nexar_wm_worker.py --serve.
    let clip_pre_path = tmp.join("clip_pre.json");
    fs::write(
        &clip_pre_path,
        r#"{"clip_id":"c_pre","frames_npy":"clip_frames.npy","init_mode":"pretrained"}"#,
    )
    .unwrap();
    let env_pre_ok = exec(
        "wm.infer",
        Tree::Obj(vec![
            (
                "model".into(),
                Tree::Str(bundle_dir.to_string_lossy().into_owned()),
            ),
            (
                "clip".into(),
                Tree::Str(clip_pre_path.to_string_lossy().into_owned()),
            ),
            ("backend".into(), Tree::Str("track-a".into())),
            (
                "cache_dir".into(),
                Tree::Str(tmp.join("infer_cache").to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wm-preok-1".into())),
        ]),
    );
    assert_eq!(env_pre_ok.exit().code(), 0, "got: {}", env_pre_ok.as_str());
    assert!(env_pre_ok.as_str().contains("\"determinism_class\":\"D2\""));

    // Live Track-A causal `infer-edit` against default synthetic worker MUST honestly refuse
    // (FROB-REF-513) rather than silently faking an edit!
    let live_causal_spec = tmp.join("live_causal_spec.json");
    fs::write(
        &live_causal_spec,
        r#"{"clip_id":"c_edit","frames_npy":"clip_frames.npy","edit":{"tap":"encoder.layer.39","mode":"add","direction":[1.0,0.0,0.0,0.0],"scale":0.5}}"#,
    )
    .unwrap();
    let env_live_syn = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            (
                "model".into(),
                Tree::Str(bundle_dir.to_string_lossy().into_owned()),
            ),
            ("mode".into(), Tree::Str("causal".into())),
            (
                "cache".into(),
                Tree::Str(live_causal_spec.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wm-livesyn-1".into())),
        ]),
    );
    assert_eq!(env_live_syn.refusal_code(), Some("FROB-REF-513"));
}

#[cfg(feature = "handlers")]
#[test]
fn wm_rollout_bias_export_uwm02_controls_and_strict_validation() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::{
        WmRolloutEnvOverrides, handler_table, with_wm_rollout_env_overrides,
    };
    use frob_verbs::registry::lookup;
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};
    use frob_worldmodel::controller::MAX_ROLLOUT_TICKS;

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    for name in [
        "wm.rollout",
        "wm.export-audit",
        "wm.probe-latent",
        "wm.audit-physics",
        "wm.dream-vs-referee",
        "wm.render-set",
        "wm.head-refine",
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

    let tmp = std::env::temp_dir().join(format!("frob_verbs_wm_step13_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    // 1. wm.rollout wires real matching `head.bias`: zero-weight head without bias has 0 shield
    // interventions, while the same zero-weight head WITH `head.bias = [5.0, 0.0, 0.0]` triggers
    // safety-shield interventions on every tick!
    let zero_head_path = tmp.join("zero_head.safetensors");
    let mut t_zero = BTreeMap::new();
    t_zero.insert(
        "head.weight".to_owned(),
        TensorData::from_f64(vec![3, 4], &[0.0; 12], TensorDtype::F64).unwrap(),
    );
    fs::write(
        &zero_head_path,
        SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors: t_zero.clone(),
        }
        .encode_canonical()
        .unwrap(),
    )
    .unwrap();

    let biased_head_path = tmp.join("biased_head.safetensors");
    let mut t_bias = t_zero.clone();
    t_bias.insert(
        "head.bias".to_owned(),
        TensorData::from_f64(vec![3], &[5.0, 0.0, 0.0], TensorDtype::F64).unwrap(),
    );
    fs::write(
        &biased_head_path,
        SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors: t_bias,
        }
        .encode_canonical()
        .unwrap(),
    )
    .unwrap();

    let diag_pooled = WmRolloutEnvOverrides {
        rollout_backend: Some(Some("diagnostic-pooled".to_owned())),
        render_backend: Some(None),
        ..Default::default()
    };
    let env_no_bias = with_wm_rollout_env_overrides(diag_pooled.clone(), || {
        exec(
            "wm.rollout",
            Tree::Obj(vec![
                ("model".into(), Tree::Str("nexar-1b".into())),
                (
                    "head".into(),
                    Tree::Str(zero_head_path.to_string_lossy().into_owned()),
                ),
                ("design".into(), Tree::Str("ackermann-a".into())),
                ("ticks".into(), Tree::Num("8".into())),
                ("idempotency_key".into(), Tree::Str("wmr-nb-1".into())),
            ]),
        )
    });
    assert_eq!(
        env_no_bias.exit().code(),
        0,
        "got: {}",
        env_no_bias.as_str()
    );
    assert_eq!(
        env_no_bias
            .tree()
            .get("result")
            .and_then(|r| r.get("shield_interventions"))
            .and_then(Tree::as_int53),
        Some(0)
    );

    let env_with_bias = with_wm_rollout_env_overrides(diag_pooled.clone(), || {
        exec(
            "wm.rollout",
            Tree::Obj(vec![
                ("model".into(), Tree::Str("nexar-1b".into())),
                (
                    "head".into(),
                    Tree::Str(biased_head_path.to_string_lossy().into_owned()),
                ),
                ("design".into(), Tree::Str("ackermann-a".into())),
                ("ticks".into(), Tree::Num("8".into())),
                ("idempotency_key".into(), Tree::Str("wmr-wb-1".into())),
            ]),
        )
    });
    assert_eq!(
        env_with_bias.exit().code(),
        0,
        "got: {}",
        env_with_bias.as_str()
    );
    assert_eq!(
        env_with_bias
            .tree()
            .get("result")
            .and_then(|r| r.get("shield_interventions"))
            .and_then(Tree::as_int53),
        Some(8)
    );
    assert_ne!(
        env_no_bias
            .tree()
            .get("result")
            .and_then(|r| r.get("command_stream_digest")),
        env_with_bias
            .tree()
            .get("result")
            .and_then(|r| r.get("command_stream_digest")),
    );
    let r_nb = env_no_bias.tree().get("result").unwrap();
    assert_eq!(
        r_nb.get("design_profile").and_then(Tree::as_str),
        Some("zoo-ackermann")
    );
    assert_eq!(
        r_nb.get("renderer").and_then(Tree::as_str),
        Some("kinematic-gym")
    );
    assert_eq!(
        r_nb.get("audit_source").and_then(Tree::as_str),
        Some("kinematic-audit")
    );
    assert_eq!(
        r_nb.get("inference_backend").and_then(Tree::as_str),
        Some("diagnostic-pooled-none")
    );
    assert_eq!(
        r_nb.get("model_source").and_then(Tree::as_str),
        Some("diagnostic-token")
    );
    assert_eq!(
        r_nb.get("diagnostic_mode").and_then(Tree::as_bool),
        Some(true)
    );
    assert_eq!(r_nb.get("task").and_then(Tree::as_str), Some("lane-keep"));
    assert_eq!(r_nb.get("arm").and_then(Tree::as_str), Some("residual"));
    assert_eq!(
        r_nb.get("physically_lawful").and_then(Tree::as_bool),
        Some(true)
    );
    assert_eq!(
        r_nb.get("collision_occurred").and_then(Tree::as_bool),
        Some(false)
    );
    assert!(
        r_nb.get("final_x_m")
            .and_then(Tree::as_f64)
            .is_some_and(|x| x > 1.0),
        "expected closed-loop forward travel: {}",
        env_no_bias.as_str()
    );

    let env_passenger = with_wm_rollout_env_overrides(diag_pooled, || {
        exec(
            "wm.rollout",
            Tree::Obj(vec![
                ("model".into(), Tree::Str("nexar-1b".into())),
                (
                    "head".into(),
                    Tree::Str(zero_head_path.to_string_lossy().into_owned()),
                ),
                ("design".into(), Tree::Str("passenger-car".into())),
                ("ticks".into(), Tree::Num("8".into())),
                ("idempotency_key".into(), Tree::Str("wmr-pc-1".into())),
            ]),
        )
    });
    assert_eq!(
        env_passenger.exit().code(),
        0,
        "got: {}",
        env_passenger.as_str()
    );
    assert_eq!(
        env_passenger
            .tree()
            .get("result")
            .and_then(|r| r.get("design_profile"))
            .and_then(Tree::as_str),
        Some("passenger-car")
    );

    // Mismatched head.bias length refuses FROB-REF-802, and excessive ticks refuse FROB-REF-802
    // even under default (non-diagnostic) mode (registered validation precedence preserved).
    let bad_bias_path = tmp.join("bad_bias.safetensors");
    let mut t_bad = t_zero;
    t_bad.insert(
        "head.bias".to_owned(),
        TensorData::from_f64(vec![2], &[1.0, 2.0], TensorDtype::F64).unwrap(),
    );
    fs::write(
        &bad_bias_path,
        SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors: t_bad,
        }
        .encode_canonical()
        .unwrap(),
    )
    .unwrap();
    let default_env = WmRolloutEnvOverrides {
        rollout_backend: Some(None),
        render_backend: Some(None),
        ..Default::default()
    };
    let env_bad_bias = with_wm_rollout_env_overrides(default_env.clone(), || {
        exec(
            "wm.rollout",
            Tree::Obj(vec![
                ("model".into(), Tree::Str("nexar-1b".into())),
                (
                    "head".into(),
                    Tree::Str(bad_bias_path.to_string_lossy().into_owned()),
                ),
                ("design".into(), Tree::Str("ackermann-a".into())),
                ("ticks".into(), Tree::Num("4".into())),
                ("idempotency_key".into(), Tree::Str("wmr-bb-1".into())),
            ]),
        )
    });
    assert_eq!(env_bad_bias.refusal_code(), Some("FROB-REF-802"));

    let env_huge_ticks = with_wm_rollout_env_overrides(default_env, || {
        exec(
            "wm.rollout",
            Tree::Obj(vec![
                ("model".into(), Tree::Str("nexar-1b".into())),
                (
                    "head".into(),
                    Tree::Str(zero_head_path.to_string_lossy().into_owned()),
                ),
                ("design".into(), Tree::Str("ackermann-a".into())),
                (
                    "ticks".into(),
                    Tree::Num((MAX_ROLLOUT_TICKS + 1).to_string()),
                ),
                ("idempotency_key".into(), Tree::Str("wmr-ht-1".into())),
            ]),
        )
    });
    assert_eq!(env_huge_ticks.refusal_code(), Some("FROB-REF-802"));

    // 2. wm.export-audit computes live UWM-02 held-out T1, noise ceiling, paired bootstrap CI,
    // and validation-only layer selection with simultaneous 95% CI directly into audit.json + REPORT.md!
    let theta = 5.0_f64.to_radians();
    let (ct, st) = (theta.cos(), theta.sin());
    let mut nom_tr = Vec::new();
    let mut yaw_tr = Vec::new();
    for i in 0..24 {
        let x = ((i as f64) * 0.37).sin() + 0.2 * ((i % 5) as f64);
        let y = ((i as f64) * 0.71).cos() - 0.1 * ((i % 3) as f64);
        nom_tr.push(format!("[{x:.6},{y:.6}]"));
        yaw_tr.push(format!("[{:.6},{:.6}]", ct * x - st * y, st * x + ct * y));
    }
    let mut nom_te = Vec::new();
    let mut yaw_te = Vec::new();
    for i in 0..8 {
        let x = 0.5 + (i as f64) * 0.2;
        let y = -0.3 + (i as f64) * 0.15;
        nom_te.push(format!("[{x:.6},{y:.6}]"));
        yaw_te.push(format!("[{:.6},{:.6}]", ct * x - st * y, st * x + ct * y));
    }
    let uwm02_audit = tmp.join("uwm02_controls_audit.json");
    fs::write(
        &uwm02_audit,
        format!(
            concat!(
                "{{",
                "\"dataset_scope\":\"synthetic\",",
                "\"yaw_t1_data\":{{\"layer\":\"encoder.layer.39\",\"yaw_delta_deg\":5.0,\"z_nom_train\":[{}],\"z_yaw_train\":[{}],\"z_nom_test\":[{}],\"z_yaw_test\":[{}]}},",
                "\"noise_ceiling_data\":{{\"stratum\":\"highway\",\"sensor_a\":[10.0,15.0,20.0,25.0],\"sensor_b\":[10.0,15.0,20.0,25.0]}},",
                "\"paired_bootstrap_data\":{{\"group_ids\":[\"g0\",\"g1\",\"g2\",\"g3\"],\"y_true\":[1.0,2.0,3.0,4.0],\"layer_pred\":[1.01,1.99,3.02,3.98],\"baseline_preds\":{{\"static_pix\":[2.5,2.5,2.5,2.5]}},\"n_boot\":64,\"seed\":11}},",
                "\"layer_selection_data\":{{\"layer_names\":[\"l0\",\"l1\"],\"val_r2_by_layer\":[0.2,0.95],\"test_group_ids\":[\"g0\",\"g1\",\"g2\",\"g3\"],\"test_y_true\":[1.0,2.0,3.0,4.0],\"test_preds_by_layer\":[[2.4,2.5,2.6,2.5],[1.01,1.99,3.02,3.98]],\"test_baseline_preds\":{{\"static_pix\":[2.5,2.5,2.5,2.5]}},\"n_boot\":64,\"seed\":11}}",
                "}}"
            ),
            nom_tr.join(","),
            yaw_tr.join(","),
            nom_te.join(","),
            yaw_te.join(","),
        ),
    )
    .unwrap();
    let uwm02_out = tmp.join("uwm02_out");
    let env_uwm02 = exec(
        "wm.export-audit",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3".into())),
            (
                "audit".into(),
                Tree::Str(uwm02_audit.to_string_lossy().into_owned()),
            ),
            (
                "out".into(),
                Tree::Str(uwm02_out.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wme-uwm02-1".into())),
        ]),
    );
    assert_eq!(env_uwm02.exit().code(), 0, "got: {}", env_uwm02.as_str());
    let audit_json = fs::read_to_string(uwm02_out.join("audit.json")).unwrap();
    assert!(audit_json.contains("\"verdict\":\"Promote\""));
    assert!(audit_json.contains("\"yaw_t1_projected_rank_k\":\"2\""));
    assert!(audit_json.contains("\"noise_ceiling:highway\":\"valid:r2=1.000000(n=4)\""));
    assert!(audit_json.contains("\"paired_bootstrap_delta_r2\":\"delta_r2="));
    assert!(audit_json.contains("\"validated_layer_selection\":\"chosen_layer=l1,"));

    // 3. Strict validation catches unknown --controls, unknown vehicle_profile, negative plan_frame_count.
    let probe_min = tmp.join("probe_min.json");
    fs::write(
        &probe_min,
        br#"{"samples":[{"clip_id":"c0","latent":[1.0,0.0],"target":1.0},{"clip_id":"c1","latent":[2.0,0.0],"target":2.0}]}"#,
    )
    .unwrap();
    let env_bad_ctrl = exec(
        "wm.probe-latent",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3".into())),
            ("mode".into(), Tree::Str("decode".into())),
            (
                "cache".into(),
                Tree::Str(probe_min.to_string_lossy().into_owned()),
            ),
            ("controls".into(), Tree::Str("bogus-ctrl".into())),
            ("idempotency_key".into(), Tree::Str("wmp-bc-1".into())),
        ]),
    );
    assert_eq!(env_bad_ctrl.refusal_code(), Some("FROB-REF-802"));

    let bad_prof_json = tmp.join("bad_prof.json");
    fs::write(
        &bad_prof_json,
        br#"{"trajectories":[{"id":"t0","vehicle_profile":"spaceship","points_xy":[[0,0],[1,0],[2,0]]}]}"#,
    )
    .unwrap();
    let env_bad_prof = exec(
        "wm.audit-physics",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3".into())),
            (
                "clips".into(),
                Tree::Str(bad_prof_json.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wma-bp-1".into())),
        ]),
    );
    assert_eq!(env_bad_prof.refusal_code(), Some("FROB-REF-802"));

    let bad_rs = tmp.join("neg_plan_rs.json");
    fs::write(&bad_rs, br#"{"plan_frame_count":-5,"frames":[]}"#).unwrap();
    let env_bad_rs = exec(
        "wm.render-set",
        Tree::Obj(vec![
            ("mode".into(), Tree::Str("check".into())),
            (
                "set".into(),
                Tree::Str(bad_rs.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmrs-neg-1".into())),
        ]),
    );
    assert_eq!(env_bad_rs.refusal_code(), Some("FROB-REF-802"));

    // 4. wm.head-refine refuses overwriting an existing symlink `out` path.
    #[cfg(unix)]
    {
        let victim = tmp.join("victim_head.txt");
        fs::write(&victim, b"preserve-me").unwrap();
        let sym_out = tmp.join("head_sym_out.safetensors");
        std::os::unix::fs::symlink(&victim, &sym_out).unwrap();
        let ref_spec = tmp.join("head_sym_spec.json");
        fs::write(
            &ref_spec,
            format!(
                r#"{{"target_tensor":"head.weight","delta_z":[0.0,0.0,0.0,2.0],"delta_action":[-0.3,0.4,0.1],"out":"{}"}}"#,
                sym_out.display()
            ),
        )
        .unwrap();
        let env_sym = exec(
            "wm.head-refine",
            Tree::Obj(vec![
                ("model".into(), Tree::Str("nexar-1b".into())),
                (
                    "head".into(),
                    Tree::Str(zero_head_path.to_string_lossy().into_owned()),
                ),
                (
                    "suite".into(),
                    Tree::Str(ref_spec.to_string_lossy().into_owned()),
                ),
                ("idempotency_key".into(), Tree::Str("wmhr-sym-1".into())),
            ]),
        );
        assert_eq!(env_sym.refusal_code(), Some("FROB-REF-802"));
        assert_eq!(fs::read_to_string(&victim).unwrap(), "preserve-me");
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(feature = "handlers")]
#[test]
fn live_wm_renderset_plan_import_check_pipeline_and_strict_type_checks() {
    exercise_renderset_pipeline(42);
}

#[cfg(feature = "handlers")]
#[test]
fn live_wm_renderset_roundtrips_full_width_seed_and_frame_time() {
    exercise_renderset_pipeline(u64::MAX - 41);
}

#[cfg(feature = "handlers")]
fn exercise_renderset_pipeline(seed: u64) {
    use std::fs;

    use frob_worldmodel::{NpyArray, RawFrame, RawFrameHeader, encode_rawframe};

    let exec = wm_runner(&["wm.render-set", "wm.export-audit"]);

    let tmp = std::env::temp_dir().join(format!(
        "frob_verbs_wm_rs_pipe_{}_{seed}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    // 1. wm.render-set --mode plan (TOML camera + families -> deterministic plan.json).
    let cam_path = tmp.join("camera.toml");
    let fam_path = tmp.join("families.toml");
    let plan_dir = tmp.join("plan_out");
    fs::write(
        &cam_path,
        concat!(
            "wheelbase_m = \"2.70\"\n",
            "width = 8\n",
            "height = 6\n",
            "fps_num = 8\n",
            "fps_den = 1\n",
            "num_frames = 4\n",
            "frame_stride = 1\n",
        ),
    )
    .unwrap();
    fs::write(
        &fam_path,
        concat!(
            "frames_per_clip = 4\n",
            "cruise_speeds_mps = [10]\n",
            "turn_speeds_mps = [10]\n",
            "turn_steer_deg = [5]\n",
            "brake_v0_mps = [20]\n",
            "brake_ax_mps2 = [-5]\n",
            "hazard_speeds_mps = [15]\n",
            "hazard_ttcs_s = [2]\n",
            "static_speeds_mps = [5]\n",
        ),
    )
    .unwrap();

    let env_plan = exec(
        "wm.render-set",
        Tree::Obj(vec![
            ("mode".into(), Tree::Str("plan".into())),
            (
                "families".into(),
                Tree::Str(fam_path.to_string_lossy().into_owned()),
            ),
            (
                "camera".into(),
                Tree::Str(cam_path.to_string_lossy().into_owned()),
            ),
            ("seed".into(), Tree::Str(seed.to_string())),
            (
                "out".into(),
                Tree::Str(plan_dir.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmrs-plan-1".into())),
        ]),
    );
    assert_eq!(
        env_plan.exit().code(),
        0,
        "wm.render-set --mode plan failed: {}",
        env_plan.as_str()
    );
    assert!(plan_dir.join("plan.json").is_file());
    let plan_digest = env_plan
        .tree()
        .get("result")
        .and_then(|r| r.get("set_digest"))
        .and_then(Tree::as_str)
        .unwrap()
        .to_owned();
    assert_eq!(plan_digest.len(), 64);

    // 2. Materialize real frob.wm.rawframe/1 captures for every planned clip & frame.
    let plan_tree = Tree::parse(&fs::read(plan_dir.join("plan.json")).unwrap()).unwrap();
    let seed_wire = if seed <= frob_core::json::INT53_MAX as u64 {
        Tree::Num(seed.to_string())
    } else {
        Tree::Str(seed.to_string())
    };
    assert_eq!(plan_tree.get("seed"), Some(&seed_wire));
    let planned_clips = plan_tree.get("clips").and_then(Tree::as_array).unwrap();
    let frames_dir = tmp.join("frames_in");
    fs::create_dir_all(&frames_dir).unwrap();
    let mut cap_clips_json = Vec::new();
    for (ci, clip) in planned_clips.iter().enumerate() {
        let cid = clip.get("clip_id").and_then(Tree::as_str).unwrap();
        let frs = clip.get("frames").and_then(Tree::as_array).unwrap();
        let mut ts_list = Vec::new();
        let mut f_paths = Vec::new();
        for (fi, fr) in frs.iter().enumerate() {
            let ts = fr.get("timestamp_ms").and_then(Tree::as_int53).unwrap();
            ts_list.push(ts.to_string());
            let mut rgba8 = Vec::with_capacity(8 * 6 * 4);
            let px = ((ci * 13 + fi * 19) % 256) as u8;
            for _ in 0..(8 * 6) {
                rgba8.extend_from_slice(&[px, px.wrapping_add(3), px.wrapping_add(7), 255]);
            }
            let rf = RawFrame {
                header: RawFrameHeader {
                    width: 8,
                    height: 6,
                    frame_index: fi,
                    route: "plain".to_owned(),
                    backend: "three-webgl-r186".to_owned(),
                },
                rgba8,
            };
            let rel = format!("{cid}_{fi:03}.rawframe");
            fs::write(frames_dir.join(&rel), encode_rawframe(&rf).unwrap()).unwrap();
            f_paths.push(format!("\"{rel}\""));
        }
        cap_clips_json.push(format!(
            "{{\"clip_id\":\"{cid}\",\"timestamps_ms\":[{}],\"frames\":[{}]}}",
            ts_list.join(","),
            f_paths.join(",")
        ));
    }
    let cap_manifest = format!(
        concat!(
            "{{\"identity\":{{\"browser\":\"chromium-130\",\"gpu_vendor\":\"swiftshader\",",
            "\"shader_hash\":\"{}\",\"seed\":{},\"same_host\":true}},",
            "\"assets\":[{{\"asset_id\":\"road_kit\",\"licence_id\":\"MIT\",\"licence_admitted\":true}}],",
            "\"pair_base_digests\":[\"aa\",\"aa\"],",
            "\"reproducibility\":{{\"bytes_reproducible_same_host\":true,\"pose_identity_bytes\":true,",
            "\"browser\":\"chromium-130\",\"platform\":\"macos\",\"route\":\"plain\",\"f3d_revision\":\"none\"}},",
            "\"clips\":[{}]}}"
        ),
        "cc".repeat(32),
        seed_wire.to_canonical().unwrap().as_str(),
        cap_clips_json.join(",")
    );
    fs::write(frames_dir.join("capture_manifest.json"), cap_manifest).unwrap();

    // 3. wm.render-set --mode import with mild Brown-Conrady distortion + keyed noise.
    let deg_path = tmp.join("degrade.toml");
    fs::write(
        &deg_path,
        "subframes = 1\nk1 = \"-0.15\"\nk2 = \"0.03\"\nnoise_shot_std = \"0.2\"\nnoise_read_std = \"1.0\"\n",
    )
    .unwrap();
    let set_dir = tmp.join("imported_set");
    let env_imp = exec(
        "wm.render-set",
        Tree::Obj(vec![
            ("mode".into(), Tree::Str("import".into())),
            (
                "plan".into(),
                Tree::Str(plan_dir.to_string_lossy().into_owned()),
            ),
            (
                "frames".into(),
                Tree::Str(frames_dir.to_string_lossy().into_owned()),
            ),
            (
                "degrade".into(),
                Tree::Str(deg_path.to_string_lossy().into_owned()),
            ),
            ("seed".into(), Tree::Str(seed.to_string())),
            (
                "out".into(),
                Tree::Str(set_dir.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmrs-imp-1".into())),
        ]),
    );
    assert_eq!(
        env_imp.exit().code(),
        0,
        "wm.render-set --mode import failed: {}",
        env_imp.as_str()
    );
    let import_digest = env_imp
        .tree()
        .get("result")
        .and_then(|r| r.get("set_digest"))
        .and_then(Tree::as_str)
        .unwrap()
        .to_owned();
    assert!(set_dir.join("renderset.json").is_file());
    assert!(set_dir.join("renderset.mark.json").is_file());
    let first_npy = set_dir.join("clips/cruise_000.npy");
    assert!(first_npy.is_file());
    let decoded_npy = NpyArray::decode_npy(&fs::read(&first_npy).unwrap()).unwrap();
    assert_eq!(decoded_npy.shape, vec![4, 6, 8, 3]);

    // 4. wm.render-set --mode check verifies the imported renderset.json with exact digest parity!
    let env_chk = exec(
        "wm.render-set",
        Tree::Obj(vec![
            ("mode".into(), Tree::Str("check".into())),
            (
                "set".into(),
                Tree::Str(
                    set_dir
                        .join("renderset.json")
                        .to_string_lossy()
                        .into_owned(),
                ),
            ),
            ("idempotency_key".into(), Tree::Str("wmrs-chk-1".into())),
        ]),
    );
    assert_eq!(
        env_chk.exit().code(),
        0,
        "wm.render-set --mode check failed: {}",
        env_chk.as_str()
    );
    let check_digest = env_chk
        .tree()
        .get("result")
        .and_then(|r| r.get("set_digest"))
        .and_then(Tree::as_str)
        .unwrap()
        .to_owned();
    assert_eq!(import_digest, check_digest);

    // The frame digest does not cover replay. Recheck the saved evidence
    // independently, including legacy records without a plan pair count.
    let saved = Tree::parse(&fs::read(set_dir.join("renderset.json")).unwrap()).unwrap();
    let identity = saved.get("identity").unwrap();
    assert_eq!(identity.get("seed"), Some(&seed_wire));
    let pair_count = plan_tree
        .get("pairs")
        .and_then(Tree::as_array)
        .unwrap()
        .len();
    assert!(pair_count > 0);
    assert_eq!(
        saved.get("plan_pair_count").and_then(Tree::as_int53),
        i64::try_from(pair_count).ok()
    );
    let recheck = |tag: &str, changes: &[(&str, Option<Tree>)]| {
        let mut fields = saved.as_object().unwrap().to_vec();
        for (key, replacement) in changes {
            fields.retain(|(name, _)| name != *key);
            if let Some(value) = replacement {
                fields.push(((*key).to_owned(), value.clone()));
            }
        }
        let path = tmp.join(format!("set-{tag}.json"));
        fs::write(&path, Tree::Obj(fields).to_canonical().unwrap().as_bytes()).unwrap();
        exec(
            "wm.render-set",
            Tree::Obj(vec![
                ("mode".into(), Tree::Str("check".into())),
                ("set".into(), Tree::Str(path.to_string_lossy().into_owned())),
                ("idempotency_key".into(), Tree::Str(format!("wmrs-{tag}"))),
            ]),
        )
    };
    // Only the final timestamp changes. Bind the digest to its exact u64
    // value, so accepting a rounded f64 would still fail the recheck.
    let changed = |object: &Tree, key: &str, value: Tree| {
        let mut fields = object.as_object().unwrap().to_vec();
        fields.iter_mut().find(|(k, _)| k == key).unwrap().1 = value;
        Tree::Obj(fields)
    };
    let rows = saved.get("frames").and_then(Tree::as_array).unwrap();
    let with_time = |time| {
        let mut frames = rows.to_vec();
        *frames.last_mut().unwrap() = changed(rows.last().unwrap(), "timestamp_ms", time);
        ("frames", Some(Tree::Arr(frames)))
    };
    let mut labels: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(frame_index, row)| frob_worldmodel::RenderFrameLabel {
            frame_index,
            timestamp_ms: u64::try_from(row.get("timestamp_ms").unwrap().as_int53().unwrap())
                .unwrap(),
            frame_digest_hex: row
                .get("frame_digest_hex")
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned(),
        })
        .collect();
    let high_time = 9_007_199_254_740_993_u64;
    labels.last_mut().unwrap().timestamp_ms = high_time;
    let digest = frob_worldmodel::compute_renderset_digest(&labels);
    let wide = recheck(
        "wide-time",
        &[
            with_time(Tree::Str(high_time.to_string())),
            ("declared_set_digest_hex", Some(Tree::Str(digest))),
        ],
    );
    assert_eq!(wide.exit().code(), 0, "{}", wide.as_str());
    for (i, bad) in [
        Tree::Str("01".into()),
        Tree::Str("+1".into()),
        Tree::Str("18446744073709551616".into()),
        Tree::Num("-1".into()),
        Tree::Num("1.5".into()),
        Tree::Bool(true),
    ]
    .into_iter()
    .enumerate()
    {
        let bad_id = ("identity", Some(changed(identity, "seed", bad.clone())));
        let bad_seed = recheck(&format!("bad-seed-{i}"), &[bad_id]);
        let bad_time = recheck(&format!("bad-time-{i}"), &[with_time(bad)]);
        assert_eq!(bad_seed.refusal_code(), Some("FROB-REF-802"));
        assert_eq!(bad_time.refusal_code(), Some("FROB-REF-802"));
    }
    let replay = |value| {
        Some(Tree::Obj(vec![(
            "bytes_reproducible_same_host".into(),
            value,
        )]))
    };
    let missing_digests = ("pair_base_digests", None);
    let no_replay = ("reproducibility", None);
    let legacy = ("plan_pair_count", None);
    let failed = ("reproducibility", replay(Tree::Bool(false)));
    for (tag, changes) in [
        ("failed", vec![failed.clone()]),
        ("missing", vec![no_replay.clone()]),
        ("null", vec![("reproducibility", replay(Tree::Null))]),
        ("no-pair", vec![missing_digests.clone()]),
        ("legacy-failed", vec![legacy.clone(), failed.clone()]),
    ] {
        let env = recheck(tag, &changes);
        assert_eq!(env.refusal_code(), Some("FROB-REF-519"), "{tag}");
        assert!(
            env.as_str().contains("pair-noise-floor"),
            "{}",
            env.as_str()
        );
    }
    let bad_digest = ("declared_set_digest_hex", Some(Tree::Str("bad".into())));
    let precedence = recheck("bad-digest", &[failed, bad_digest]);
    assert_eq!(precedence.refusal_code(), Some("FROB-REF-519"));
    assert!(precedence.as_str().contains("digest-mismatch"));
    for (tag, field) in [
        (
            "bad-count",
            ("plan_pair_count", Some(Tree::Num("-1".into()))),
        ),
        ("bad-record", ("reproducibility", Some(Tree::Bool(true)))),
        (
            "bad-flag",
            ("reproducibility", replay(Tree::Num("1".into()))),
        ),
    ] {
        assert_eq!(recheck(tag, &[field]).refusal_code(), Some("FROB-REF-802"));
    }
    assert_eq!(recheck("legacy", &[legacy]).exit().code(), 0);
    let plain = ("plan_pair_count", Some(Tree::Num("0".into())));
    let dataset = recheck("plain", &[plain, missing_digests, no_replay]);
    assert_eq!(dataset.exit().code(), 0, "{}", dataset.as_str());
    assert_eq!(
        dataset
            .tree()
            .get("result")
            .and_then(|result| result.get("set_digest"))
            .and_then(Tree::as_str),
        Some(import_digest.as_str())
    );

    // 5. Negative controls: non-monotone (k1, k2) refuses FROB-REF-802; wrong JSON types refuse FROB-REF-802.
    let bad_deg = tmp.join("bad_degrade.toml");
    fs::write(&bad_deg, "subframes = 1\nk1 = \"-0.8\"\nk2 = \"0.0\"\n").unwrap();
    let env_bad_deg = exec(
        "wm.render-set",
        Tree::Obj(vec![
            ("mode".into(), Tree::Str("import".into())),
            (
                "plan".into(),
                Tree::Str(plan_dir.to_string_lossy().into_owned()),
            ),
            (
                "frames".into(),
                Tree::Str(frames_dir.to_string_lossy().into_owned()),
            ),
            (
                "degrade".into(),
                Tree::Str(bad_deg.to_string_lossy().into_owned()),
            ),
            (
                "out".into(),
                Tree::Str(tmp.join("bad_out").to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmrs-bad-deg".into())),
        ]),
    );
    assert_eq!(env_bad_deg.refusal_code(), Some("FROB-REF-802"));

    let bad_type_rs = tmp.join("bad_type_rs.json");
    fs::write(
        &bad_type_rs,
        br#"{"plan_frame_count":1,"frames":[{"frame_index":0,"timestamp_ms":0,"frame_digest_hex":"aa"}],"identity":{"browser":"chromium","gpu_vendor":"m5","shader_hash":"bb","seed":1,"same_host":"yes"},"assets":[],"declared_set_digest_hex":"aa"}"#,
    )
    .unwrap();
    let env_bad_type = exec(
        "wm.render-set",
        Tree::Obj(vec![
            ("mode".into(), Tree::Str("check".into())),
            (
                "set".into(),
                Tree::Str(bad_type_rs.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmrs-bad-type".into())),
        ]),
    );
    assert_eq!(env_bad_type.refusal_code(), Some("FROB-REF-802"));

    let bad_nc_audit = tmp.join("bad_nc_audit.json");
    fs::write(
        &bad_nc_audit,
        br#"{"dataset_scope":"synthetic","noise_ceiling_data":{"stratum":"dry","sensor_a":[1,2,3],"sensor_b":[1,2,3],"scene_noise_correlated":"yes"}}"#,
    )
    .unwrap();
    let env_bad_nc = exec(
        "wm.export-audit",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("badas3".into())),
            (
                "audit".into(),
                Tree::Str(bad_nc_audit.to_string_lossy().into_owned()),
            ),
            (
                "out".into(),
                Tree::Str(tmp.join("bad_nc_out").to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wme-bad-nc".into())),
        ]),
    );
    assert_eq!(env_bad_nc.refusal_code(), Some("FROB-REF-802"));

    // 6. Strict typing on optional `out`/`degrade` args, non-object `frames[*]` in check mode,
    // and live planning against the frozen repo fixtures under fixtures/wm/renderset/.
    let bad_frames_rs = tmp.join("bad_frames_rs.json");
    fs::write(
        &bad_frames_rs,
        br#"{"plan_frame_count":1,"frames":["not-an-object"],"identity":{"browser":"chromium","gpu_vendor":"m5","shader_hash":"bb","seed":1,"same_host":true},"assets":[],"declared_set_digest_hex":"aa"}"#,
    )
    .unwrap();
    let env_bad_fr = exec(
        "wm.render-set",
        Tree::Obj(vec![
            ("mode".into(), Tree::Str("check".into())),
            (
                "set".into(),
                Tree::Str(bad_frames_rs.to_string_lossy().into_owned()),
            ),
            ("idempotency_key".into(), Tree::Str("wmrs-bad-fr".into())),
        ]),
    );
    assert_eq!(env_bad_fr.refusal_code(), Some("FROB-REF-802"));

    let repo_fix =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/wm/renderset");
    let env_repo_plan = exec(
        "wm.render-set",
        Tree::Obj(vec![
            ("mode".into(), Tree::Str("plan".into())),
            (
                "families".into(),
                Tree::Str(
                    repo_fix
                        .join("families.toml")
                        .to_string_lossy()
                        .into_owned(),
                ),
            ),
            (
                "camera".into(),
                Tree::Str(repo_fix.join("camera.toml").to_string_lossy().into_owned()),
            ),
            ("seed".into(), Tree::Str("1".into())),
            ("idempotency_key".into(), Tree::Str("wmrs-repo-plan".into())),
        ]),
    );
    assert_eq!(
        env_repo_plan.exit().code(),
        0,
        "frozen fixtures plan failed: {}",
        env_repo_plan.as_str()
    );
    assert_eq!(
        env_repo_plan
            .tree()
            .get("result")
            .and_then(|r| r.get("frame_count"))
            .and_then(Tree::as_int53),
        Some(272)
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(feature = "handlers")]
#[test]
fn wm_rollout_prevents_silent_substitution_and_wires_task_arm() {
    use std::fs;

    use frob_verbs::dispatch::{
        Dispatch, DispatchCx, Frame, InProcess, InputSchema, Pipeline, Request,
    };
    use frob_verbs::handlers::{
        WmRolloutEnvOverrides, handler_table, with_wm_rollout_env_overrides,
    };
    use frob_verbs::registry::lookup;
    use frob_weights::safetensors::{SafeTensorsArchive, TensorData};
    use frob_weights::{TensorDtype, domain_hash_hex};

    let registry = embedded_registry().unwrap();
    let mut schemas = BTreeMap::new();
    let entry = lookup("wm.rollout").unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
    schemas.insert(
        "wm.rollout".to_owned(),
        InputSchema::compile_for(entry, &merged, registry).unwrap(),
    );
    let pipeline = Pipeline::new(VERBS.to_vec(), schemas, registry.clone());
    let runner = InProcess::new(pipeline, handler_table()).with_store_path(scratch_meter_store());
    let cx = DispatchCx::new();

    let exec = |args: Tree| {
        let mut stream = runner
            .submit(&cx, &Request::new("wm.rollout", args))
            .unwrap();
        match stream.next_frame(&cx).unwrap().unwrap() {
            Frame::Envelope(env) => env,
            Frame::Progress(_) => panic!("unexpected progress frame"),
        }
    };

    let tmp = std::env::temp_dir().join(format!(
        "frob_verbs_wm_rollout_styy5_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    // Heads: zero, biased ([5,0,0]), and non-constant (input-dependent weights, zero bias).
    let write_head = |name: &str, weights: &[f64], bias: Option<&[f64]>| {
        let path = tmp.join(name);
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "head.weight".to_owned(),
            TensorData::from_f64(vec![3, 4], weights, TensorDtype::F64).unwrap(),
        );
        if let Some(b) = bias {
            tensors.insert(
                "head.bias".to_owned(),
                TensorData::from_f64(vec![3], b, TensorDtype::F64).unwrap(),
            );
        }
        fs::write(
            &path,
            SafeTensorsArchive {
                metadata: BTreeMap::new(),
                tensors,
            }
            .encode_canonical()
            .unwrap(),
        )
        .unwrap();
        path.to_string_lossy().into_owned()
    };
    let zero_head = write_head("zero_head.safetensors", &[0.0; 12], None);
    let biased_head = write_head(
        "biased_head.safetensors",
        &[0.0; 12],
        Some(&[5.0, 0.0, 0.0]),
    );
    let nonconst_head = write_head(
        "nonconst_head.safetensors",
        &[
            0.25, -0.15, 0.12, -0.08, // steer depends on state features
            0.05, 0.05, 0.30, -0.10, // throttle depends on speed & obstacle features
            -0.05, 0.05, -0.20, 0.15, // brake depends on state features
        ],
        None,
    );

    // Helper: create a verified bundle directory (manifest-only or live checkpoint with config.json).
    let write_bundle = |dir_name: &str, model_id: &str, with_live_checkpoint: bool| {
        let dir = tmp.join(dir_name);
        fs::create_dir_all(&dir).unwrap();
        let manifest_str = format!(
            concat!(
                "schema = \"frob.worldmodel/1\"\n",
                "model_id = \"{}\"\n",
                "backend_hint = \"track-a\"\n",
                "latent_dim = 4\n",
                "[input]\n",
                "num_frames = 2\n",
                "fps_num = 8\n",
                "fps_den = 1\n",
                "frame_stride = 1\n",
                "width = 4\n",
                "height = 4\n",
                "resize = \"squash_area\"\n",
                "[[head]]\n",
                "name = \"speed_mps\"\n",
                "kind = \"speed\"\n",
                "output_shape = []\n",
                "unit = \"m/s\"\n",
                "frame = \"ego\"\n",
                "[decoder]\n",
                "has_video_decoder = false\n",
                "[taps]\n",
                "read = [\"encoder.layer.39\"]\n",
                "write = [\"encoder.layer.39\"]\n",
                "[licence]\n",
                "license_id = \"Apache-2.0\"\n",
                "[worker]\n",
                "supports_random_init = false\n",
                "[lineage]\n",
                "backbone_cotrained_with_heads = \"no\"\n",
                "example_clips_in_training = \"no\"\n",
                "[authorization]\n",
                "execution_authorized = false\n",
                "hardware_safety_signoff = false\n",
                "sim_to_real_certified = false\n",
                "[source]\n",
                "\"latent_dim\" = \"test\"\n",
                "\"input.num_frames\" = \"test\"\n",
                "\"input.fps_num\" = \"test\"\n",
                "\"input.fps_den\" = \"test\"\n",
                "\"input.frame_stride\" = \"test\"\n",
                "\"input.width\" = \"test\"\n",
                "\"input.height\" = \"test\"\n",
                "\"input.resize\" = \"test\"\n",
                "\"head.speed_mps\" = \"test\"\n",
                "\"decoder.has_video_decoder\" = \"test\"\n",
                "\"taps.read\" = \"test\"\n",
                "\"taps.write\" = \"test\"\n",
                "\"licence.license_id\" = \"test\"\n",
                "\"worker.supports_random_init\" = \"test\"\n",
                "\"lineage.backbone_cotrained_with_heads\" = \"test\"\n",
                "\"lineage.example_clips_in_training\" = \"test\"\n",
            ),
            model_id
        );
        fs::write(dir.join("model_manifest.toml"), manifest_str.as_bytes()).unwrap();
        let mut files_toml = format!(
            "\"model_manifest.toml\" = \"b3:{}\"\n",
            domain_hash_hex("frob.wm.file/1", manifest_str.as_bytes())
        );
        if with_live_checkpoint {
            let cfg_bytes = br#"{"architectures":["TestWm"]}"#;
            let st_bytes = b"ST_LIVE_PLACEHOLDER";
            fs::write(dir.join("config.json"), cfg_bytes).unwrap();
            fs::write(dir.join("model.safetensors"), st_bytes).unwrap();
            files_toml.push_str(&format!(
                "\"config.json\" = \"b3:{}\"\n\"model.safetensors\" = \"b3:{}\"\n",
                domain_hash_hex("frob.wm.file/1", cfg_bytes),
                domain_hash_hex("frob.wm.file/1", st_bytes)
            ));
        } else {
            let w_bytes = b"manifest-only-weights";
            fs::write(dir.join("weights.bin"), w_bytes).unwrap();
            files_toml.push_str(&format!(
                "\"weights.bin\" = \"b3:{}\"\n",
                domain_hash_hex("frob.wm.file/1", w_bytes)
            ));
        }
        let lic = format!(
            concat!(
                "model_id = \"{}\"\n",
                "license_id = \"Apache-2.0\"\n",
                "commercial_ok = true\n",
                "redistribution_ok = true\n",
                "source_ref = \"https://example.invalid/{}\"\n",
                "[files]\n",
                "{}",
            ),
            model_id, model_id, files_toml
        );
        fs::write(dir.join("model_license.toml"), lic.as_bytes()).unwrap();
        dir.to_string_lossy().into_owned()
    };
    let manifest_bundle = write_bundle("manifest_bundle", "badas3-manifest", false);
    let live_bundle = write_bundle("live_bundle", "badas3-live", true);

    let base_args = |model: &str, head: &str, key: &str| {
        Tree::Obj(vec![
            ("model".into(), Tree::Str(model.into())),
            ("head".into(), Tree::Str(head.into())),
            ("design".into(), Tree::Str("ackermann-a".into())),
            ("ticks".into(), Tree::Num("8".into())),
            ("idempotency_key".into(), Tree::Str(key.into())),
        ])
    };

    // 1. Default (unset backend): BOTH token and verified directory and render=true refuse FROB-REF-724 (exit 5),
    // with pointer /mechanism and zero scored result / model receipt.
    let unset_env = WmRolloutEnvOverrides {
        rollout_backend: Some(None),
        render_backend: Some(None),
        ..Default::default()
    };
    for (label, model, render, key) in [
        ("token", "wm:0000", false, "styy5-unavail-tok"),
        (
            "manifest-dir",
            manifest_bundle.as_str(),
            false,
            "styy5-unavail-mdir",
        ),
        (
            "live-dir",
            live_bundle.as_str(),
            false,
            "styy5-unavail-ldir",
        ),
        ("render-true", "wm:0000", true, "styy5-unavail-rend"),
    ] {
        let mut pairs = vec![
            ("model".into(), Tree::Str(model.into())),
            ("head".into(), Tree::Str(zero_head.clone())),
            ("design".into(), Tree::Str("ackermann-a".into())),
            ("ticks".into(), Tree::Num("8".into())),
            ("idempotency_key".into(), Tree::Str(key.into())),
        ];
        if render {
            pairs.push(("render".into(), Tree::Bool(true)));
        }
        let env = with_wm_rollout_env_overrides(unset_env.clone(), || exec(Tree::Obj(pairs)));
        assert_eq!(env.exit().code(), 5, "{label}: {}", env.as_str());
        assert_eq!(env.refusal_code(), Some("FROB-REF-724"), "{label}");
        assert_eq!(
            env.tree()
                .get("refusal")
                .and_then(|r| r.get("pointer"))
                .and_then(Tree::as_str),
            Some("/mechanism"),
            "{label}: {}",
            env.as_str()
        );
        assert!(
            env.tree().get("result").is_none(),
            "{label} leaked scored result"
        );
    }

    // 2. Misspelled/unknown rollout backend and render backend refuse FROB-REF-802 (exit 3), never falling back.
    for typo in ["trck-a", "synthetic", "pooled", "mock"] {
        let env = with_wm_rollout_env_overrides(
            WmRolloutEnvOverrides {
                rollout_backend: Some(Some(typo.to_owned())),
                render_backend: Some(None),
                ..Default::default()
            },
            || {
                exec(base_args(
                    "wm:0000",
                    &zero_head,
                    &format!("styy5-typo-{typo}"),
                ))
            },
        );
        assert_eq!(env.exit().code(), 3, "typo={typo}: {}", env.as_str());
        assert_eq!(env.refusal_code(), Some("FROB-REF-802"));
        assert_eq!(
            env.tree()
                .get("refusal")
                .and_then(|r| r.get("pointer"))
                .and_then(Tree::as_str),
            Some("/FROB_WM_ROLLOUT_BACKEND")
        );
        assert!(env.tree().get("result").is_none());
    }

    let env_bad_render_env = with_wm_rollout_env_overrides(
        WmRolloutEnvOverrides {
            rollout_backend: Some(Some("diagnostic-pooled".to_owned())),
            render_backend: Some(Some("wgl2".to_owned())),
            ..Default::default()
        },
        || exec(base_args("wm:0000", &zero_head, "styy5-bad-renv")),
    );
    assert_eq!(env_bad_render_env.exit().code(), 3);
    assert_eq!(env_bad_render_env.refusal_code(), Some("FROB-REF-802"));
    assert_eq!(
        env_bad_render_env
            .tree()
            .get("refusal")
            .and_then(|r| r.get("pointer"))
            .and_then(Tree::as_str),
        Some("/FROB_WM_RENDER_BACKEND")
    );

    let env_render_conflict = with_wm_rollout_env_overrides(
        WmRolloutEnvOverrides {
            rollout_backend: Some(Some("diagnostic-pooled".to_owned())),
            render_backend: Some(Some("kinematic-gym".to_owned())),
            ..Default::default()
        },
        || {
            exec(Tree::Obj(vec![
                ("model".into(), Tree::Str("wm:0000".into())),
                ("head".into(), Tree::Str(zero_head.clone())),
                ("design".into(), Tree::Str("ackermann-a".into())),
                ("ticks".into(), Tree::Num("8".into())),
                ("render".into(), Tree::Bool(true)),
                ("idempotency_key".into(), Tree::Str("styy5-rconf".into())),
            ]))
        },
    );
    assert_eq!(env_render_conflict.exit().code(), 3);
    assert_eq!(env_render_conflict.refusal_code(), Some("FROB-REF-802"));
    assert_eq!(
        env_render_conflict
            .tree()
            .get("refusal")
            .and_then(|r| r.get("pointer"))
            .and_then(Tree::as_str),
        Some("/render")
    );

    // 3. Track-A with unresolved non-dir token or manifest-only bundle (no config.json) refuses FROB-REF-724
    // at /model, preventing any hidden pooled or `--mode synthetic` fallback!
    let track_a_env = WmRolloutEnvOverrides {
        rollout_backend: Some(Some("track-a".to_owned())),
        render_backend: Some(None),
        ..Default::default()
    };
    let env_ta_token = with_wm_rollout_env_overrides(track_a_env.clone(), || {
        exec(base_args("wm:0000", &zero_head, "styy5-ta-tok"))
    });
    assert_eq!(env_ta_token.exit().code(), 5);
    assert_eq!(env_ta_token.refusal_code(), Some("FROB-REF-724"));
    assert_eq!(
        env_ta_token
            .tree()
            .get("refusal")
            .and_then(|r| r.get("pointer"))
            .and_then(Tree::as_str),
        Some("/model")
    );

    let env_ta_manifest_only = with_wm_rollout_env_overrides(track_a_env, || {
        exec(base_args(&manifest_bundle, &zero_head, "styy5-ta-manifest"))
    });
    let reply = env_ta_manifest_only.as_str();
    assert_eq!(env_ta_manifest_only.exit().code(), 5, "{reply}");
    assert_eq!(
        env_ta_manifest_only.refusal_code(),
        Some("FROB-REF-724"),
        "{reply}"
    );
    assert!(env_ta_manifest_only.tree().get("result").is_none());
    assert_eq!(
        env_ta_manifest_only
            .tree()
            .get("refusal")
            .and_then(|r| r.get("pointer"))
            .and_then(Tree::as_str),
        Some("/model")
    );

    // 4. Track-A with live checkpoint dir + missing or crashing worker refuses FROB-REF-513 (never falls back!).
    let env_ta_missing_worker = with_wm_rollout_env_overrides(
        WmRolloutEnvOverrides {
            rollout_backend: Some(Some("track-a".to_owned())),
            render_backend: Some(None),
            worker_script: Some(Some(
                tmp.join("does_not_exist_worker.py")
                    .to_string_lossy()
                    .into_owned(),
            )),
            ..Default::default()
        },
        || exec(base_args(&live_bundle, &zero_head, "styy5-ta-miss")),
    );
    assert_eq!(env_ta_missing_worker.refusal_code(), Some("FROB-REF-513"));
    assert!(env_ta_missing_worker.tree().get("result").is_none());

    let crash_worker = tmp.join("crash_worker.py");
    fs::write(
        &crash_worker,
        b"import sys\nsys.stderr.write('injected track-a crash\\n')\nsys.exit(1)\n",
    )
    .unwrap();
    let env_ta_crash = with_wm_rollout_env_overrides(
        WmRolloutEnvOverrides {
            rollout_backend: Some(Some("track-a".to_owned())),
            render_backend: Some(None),
            worker_script: Some(Some(crash_worker.to_string_lossy().into_owned())),
            worker_python: Some(Some("python3".to_owned())),
            ..Default::default()
        },
        || exec(base_args(&live_bundle, &zero_head, "styy5-ta-crash")),
    );
    assert_eq!(env_ta_crash.refusal_code(), Some("FROB-REF-513"));
    assert!(env_ta_crash.tree().get("result").is_none());

    // 5. Visual renderer failure (render=true OR FROB_WM_RENDER_BACKEND=webgl2) refuses FROB-REF-513,
    // never silently falling back to kinematic-gym!
    let missing_render = tmp
        .join("missing_capture.mjs")
        .to_string_lossy()
        .into_owned();
    let env_render_flag_fail = with_wm_rollout_env_overrides(
        WmRolloutEnvOverrides {
            rollout_backend: Some(Some("diagnostic-pooled".to_owned())),
            render_backend: Some(None),
            render_script: Some(Some(missing_render.clone())),
            ..Default::default()
        },
        || {
            exec(Tree::Obj(vec![
                ("model".into(), Tree::Str("wm:0000".into())),
                ("head".into(), Tree::Str(zero_head.clone())),
                ("design".into(), Tree::Str("ackermann-a".into())),
                ("ticks".into(), Tree::Num("8".into())),
                ("render".into(), Tree::Bool(true)),
                ("idempotency_key".into(), Tree::Str("styy5-rfail-1".into())),
            ]))
        },
    );
    assert_eq!(env_render_flag_fail.refusal_code(), Some("FROB-REF-513"));
    assert!(env_render_flag_fail.tree().get("result").is_none());

    let env_render_env_fail = with_wm_rollout_env_overrides(
        WmRolloutEnvOverrides {
            rollout_backend: Some(Some("diagnostic-pooled".to_owned())),
            render_backend: Some(Some("webgl2".to_owned())),
            render_script: Some(Some(missing_render)),
            ..Default::default()
        },
        || exec(base_args("wm:0000", &zero_head, "styy5-rfail-2")),
    );
    assert_eq!(env_render_env_fail.refusal_code(), Some("FROB-REF-513"));
    assert!(env_render_env_fail.tree().get("result").is_none());

    // 6. Explicit diagnostic-pooled vs diagnostic-synthetic on verified bundle + non-constant head:
    // both emit diagnostic-mode warning, honest model_source/inference_backend/audit_source,
    // no-claim reality, false auth flags, and distinct command_stream_digest!
    let env_dir_pooled = with_wm_rollout_env_overrides(
        WmRolloutEnvOverrides {
            rollout_backend: Some(Some("diagnostic-pooled".to_owned())),
            render_backend: Some(None),
            ..Default::default()
        },
        || {
            exec(base_args(
                &manifest_bundle,
                &nonconst_head,
                "styy5-dir-pool",
            ))
        },
    );
    assert_eq!(
        env_dir_pooled.exit().code(),
        0,
        "{}",
        env_dir_pooled.as_str()
    );
    let r_dp = env_dir_pooled.tree().get("result").unwrap();
    assert_eq!(
        r_dp.get("model").and_then(Tree::as_str),
        Some("badas3-manifest")
    );
    assert_eq!(
        r_dp.get("model_source").and_then(Tree::as_str),
        Some("verified-bundle-uninvoked")
    );
    assert_eq!(
        r_dp.get("inference_backend").and_then(Tree::as_str),
        Some("diagnostic-pooled-none")
    );
    assert_eq!(
        r_dp.get("diagnostic_mode").and_then(Tree::as_bool),
        Some(true)
    );
    assert_eq!(
        r_dp.get("audit_source").and_then(Tree::as_str),
        Some("kinematic-audit")
    );
    assert_eq!(
        r_dp.get("execution_authorized").and_then(Tree::as_bool),
        Some(false)
    );
    assert_eq!(
        r_dp.get("hardware_safety_signoff").and_then(Tree::as_bool),
        Some(false)
    );
    assert_eq!(
        r_dp.get("sim_to_real_certified").and_then(Tree::as_bool),
        Some(false)
    );
    assert_eq!(
        env_dir_pooled
            .tree()
            .get("evidence")
            .and_then(|e| e.get("reality"))
            .and_then(Tree::as_str),
        Some("no-claim")
    );
    assert!(
        env_dir_pooled
            .tree()
            .get("warnings")
            .and_then(Tree::as_array)
            .is_some_and(|ws| ws
                .iter()
                .any(|w| w.get("code").and_then(Tree::as_str) == Some("diagnostic-mode"))),
        "missing diagnostic-mode warning: {}",
        env_dir_pooled.as_str()
    );

    let env_dir_synth = with_wm_rollout_env_overrides(
        WmRolloutEnvOverrides {
            rollout_backend: Some(Some("diagnostic-synthetic".to_owned())),
            render_backend: Some(None),
            ..Default::default()
        },
        || exec(base_args(&manifest_bundle, &nonconst_head, "styy5-dir-syn")),
    );
    assert_eq!(env_dir_synth.exit().code(), 0, "{}", env_dir_synth.as_str());
    let r_ds = env_dir_synth.tree().get("result").unwrap();
    assert_eq!(
        r_ds.get("model_source").and_then(Tree::as_str),
        Some("verified-bundle-synthetic-mock")
    );
    assert_eq!(
        r_ds.get("inference_backend").and_then(Tree::as_str),
        Some("diagnostic-synthetic-mock")
    );
    assert_ne!(
        r_dp.get("command_stream_digest"),
        r_ds.get("command_stream_digest"),
        "non-constant head must produce different commands under pooled vs synthetic features"
    );

    // 7. Distinct requested tasks (`lane-keep` vs `obstacle-avoid` vs `curve-entry`) and unknown task (802).
    let diag_pool_env = WmRolloutEnvOverrides {
        rollout_backend: Some(Some("diagnostic-pooled".to_owned())),
        render_backend: Some(None),
        ..Default::default()
    };
    let run_task_arm = |head: &str, task: &str, arm: &str, key: &str| {
        with_wm_rollout_env_overrides(diag_pool_env.clone(), || {
            exec(Tree::Obj(vec![
                ("model".into(), Tree::Str("wm:0000".into())),
                ("head".into(), Tree::Str(head.into())),
                ("design".into(), Tree::Str("ackermann-a".into())),
                ("task".into(), Tree::Str(task.into())),
                ("arm".into(), Tree::Str(arm.into())),
                ("ticks".into(), Tree::Num("8".into())),
                ("idempotency_key".into(), Tree::Str(key.into())),
            ]))
        })
    };
    let t_lane = run_task_arm(&nonconst_head, "lane-keep", "residual", "styy5-t-lane");
    let t_obs = run_task_arm(&nonconst_head, "obstacle-avoid", "residual", "styy5-t-obs");
    let t_curve = run_task_arm(&nonconst_head, "curve-entry", "residual", "styy5-t-curve");
    for (name, env, expected_task) in [
        ("lane-keep", &t_lane, "lane-keep"),
        ("obstacle-avoid", &t_obs, "obstacle-avoid"),
        ("curve-entry", &t_curve, "curve-entry"),
    ] {
        assert_eq!(env.exit().code(), 0, "{name}: {}", env.as_str());
        assert_eq!(
            env.tree()
                .get("result")
                .and_then(|r| r.get("task"))
                .and_then(Tree::as_str),
            Some(expected_task)
        );
    }
    let d_lane = t_lane
        .tree()
        .get("result")
        .unwrap()
        .get("command_stream_digest");
    let d_obs = t_obs
        .tree()
        .get("result")
        .unwrap()
        .get("command_stream_digest");
    let d_curve = t_curve
        .tree()
        .get("result")
        .unwrap()
        .get("command_stream_digest");
    assert_ne!(d_lane, d_obs, "lane-keep vs obstacle-avoid must differ");
    assert_ne!(d_lane, d_curve, "lane-keep vs curve-entry must differ");
    assert_ne!(d_obs, d_curve, "obstacle-avoid vs curve-entry must differ");
    let clr_lane = t_lane
        .tree()
        .get("result")
        .unwrap()
        .get("min_obstacle_clearance_m")
        .and_then(Tree::as_f64)
        .unwrap();
    let clr_obs = t_obs
        .tree()
        .get("result")
        .unwrap()
        .get("min_obstacle_clearance_m")
        .and_then(Tree::as_f64)
        .unwrap();
    assert!(
        clr_obs < clr_lane,
        "obstacle-avoid ({clr_obs}) should be closer to obstacle than lane-keep ({clr_lane})"
    );
    let lat_lane = t_lane
        .tree()
        .get("result")
        .unwrap()
        .get("max_abs_lateral_error_m")
        .and_then(Tree::as_f64)
        .unwrap();
    let lat_curve = t_curve
        .tree()
        .get("result")
        .unwrap()
        .get("max_abs_lateral_error_m")
        .and_then(Tree::as_f64)
        .unwrap();
    assert!(
        lat_curve > lat_lane,
        "curve-entry ({lat_curve}) should have larger lateral error than lane-keep ({lat_lane})"
    );

    let t_bad = run_task_arm(&zero_head, "unknown-task", "residual", "styy5-t-bad");
    assert_eq!(t_bad.exit().code(), 3);
    assert_eq!(t_bad.refusal_code(), Some("FROB-REF-802"));
    assert_eq!(
        t_bad
            .tree()
            .get("refusal")
            .and_then(|r| r.get("pointer"))
            .and_then(Tree::as_str),
        Some("/task")
    );

    // 8. Baseline vs residual arm comparison:
    //   - Biased head: baseline has 0 interventions, residual has 8 interventions.
    //   - Non-constant head: residual differs from baseline AND from zero head (catches head bypass),
    //     while baseline matches zero head!
    let b_bias = run_task_arm(&biased_head, "lane-keep", "baseline", "styy5-arm-bb");
    let r_bias = run_task_arm(&biased_head, "lane-keep", "residual", "styy5-arm-br");
    assert_eq!(
        b_bias
            .tree()
            .get("result")
            .and_then(|r| r.get("shield_interventions"))
            .and_then(Tree::as_int53),
        Some(0)
    );
    assert_eq!(
        r_bias
            .tree()
            .get("result")
            .and_then(|r| r.get("shield_interventions"))
            .and_then(Tree::as_int53),
        Some(8)
    );
    assert_eq!(
        b_bias
            .tree()
            .get("result")
            .and_then(|r| r.get("arm"))
            .and_then(Tree::as_str),
        Some("baseline")
    );
    assert_eq!(
        r_bias
            .tree()
            .get("result")
            .and_then(|r| r.get("arm"))
            .and_then(Tree::as_str),
        Some("residual")
    );

    let b_nc = run_task_arm(&nonconst_head, "lane-keep", "baseline", "styy5-arm-ncb");
    let r_nc = run_task_arm(&nonconst_head, "lane-keep", "residual", "styy5-arm-ncr");
    let r_zero = run_task_arm(&zero_head, "lane-keep", "residual", "styy5-arm-zr");
    assert_ne!(
        r_nc.tree()
            .get("result")
            .unwrap()
            .get("command_stream_digest"),
        b_nc.tree()
            .get("result")
            .unwrap()
            .get("command_stream_digest"),
        "non-constant head residual must differ from baseline arm"
    );
    assert_ne!(
        r_nc.tree()
            .get("result")
            .unwrap()
            .get("command_stream_digest"),
        r_zero
            .tree()
            .get("result")
            .unwrap()
            .get("command_stream_digest"),
        "non-constant head residual must differ from zero head (catches head bypass)"
    );
    assert_eq!(
        b_nc.tree()
            .get("result")
            .unwrap()
            .get("command_stream_digest"),
        r_zero
            .tree()
            .get("result")
            .unwrap()
            .get("command_stream_digest"),
        "baseline arm must match zero-residual control"
    );

    let a_bad = run_task_arm(&zero_head, "lane-keep", "unknown-arm", "styy5-a-bad");
    assert_eq!(a_bad.exit().code(), 3);
    assert_eq!(a_bad.refusal_code(), Some("FROB-REF-802"));
    assert_eq!(
        a_bad
            .tree()
            .get("refusal")
            .and_then(|r| r.get("pointer"))
            .and_then(Tree::as_str),
        Some("/arm")
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(feature = "handlers")]
/// `golden` carrying the stack receipt of `answer`. The receipt names the build and moves with the
/// stack lock; `stack_receipt_on_every_envelope` checks it. Every other byte stays the golden's own.
fn with_stack_receipt_of(golden: &str, answer: &str) -> String {
    const KEY: &str = "\"stack_receipt\":\"sr:";
    let hex = |text: &str| {
        let at = text.find(KEY).expect("answer carries a stack receipt") + KEY.len();
        at..at + 64
    };
    let mut stamped = golden.to_owned();
    stamped.replace_range(hex(golden), &answer[hex(answer)]);
    stamped
}

#[cfg(feature = "handlers")]
#[test]
fn wm_golden_help_snapshots_match_operator_help() {
    let registry = embedded_registry().expect("embedded refusal registry");
    let golden_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("locate workspace root from CARGO_MANIFEST_DIR")
        .join("fixtures/golden/verbs/wm");

    let mut mismatches = Vec::new();
    for entry in wm_rows() {
        let short = entry.name.strip_prefix("wm.").unwrap_or(entry.name);
        let golden_path = golden_dir.join(format!("{short}.help.json"));
        let golden = std::fs::read_to_string(&golden_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", golden_path.display()));
        let answer = frob_verbs::operator::help(entry, registry)
            .unwrap_or_else(|e| panic!("operator::help({}): {e:?}", entry.name));
        let wire = frob_verbs::dispatch::WireEnvelope::from_envelope(&answer, registry)
            .unwrap_or_else(|e| panic!("WireEnvelope::from_envelope({}): {e}", entry.name));
        let actual = format!("{}\n", wire.as_str());
        if actual != with_stack_receipt_of(&golden, &actual) {
            mismatches.push(format!("WM_HELP_JSON|{short}|{}", wire.as_str()));
        }
    }
    assert!(
        mismatches.is_empty(),
        "stale fixtures/golden/verbs/wm/*.help.json ({} differing):\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

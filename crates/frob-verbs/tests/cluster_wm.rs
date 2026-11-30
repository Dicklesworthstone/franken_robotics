//! `VERBS-wm` registry and M0 live-handler tests (`WP-83`, `GATE-TETHER-02`, `GATE-WM-01`).

use std::collections::{BTreeMap, BTreeSet};

use frob_verbs::envelope::{Schema, Tree, embedded_registry};
use frob_verbs::registry::{
    Kind, MAX_TOOLS_PER_TASK_CLUSTER, Milestone, Tier, VERBS, VerbEntry, lookup_schema, lookup_tool,
};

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
        let raw = lookup_schema(row.input_schema.as_str()).unwrap();
        let codes = row.all_refusals_with(raw, registry);
        if row.name == "wm.render-set" {
            assert!(codes.iter().any(|c| c.code == 519));
        } else {
            assert!(
                codes.iter().any(|c| c.code == 512),
                "{} missing 512",
                row.name
            );
        }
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
    let runner = InProcess::new(pipeline, handler_table());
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

    // 3. M6 wm.rollout honestly returns FROB-REF-724 (exit 5).
    let env_rollout = exec(
        "wm.rollout",
        Tree::Obj(vec![
            ("model".into(), Tree::Str("nexar-1b".into())),
            ("head".into(), Tree::Str("head.safetensors".into())),
            ("design".into(), Tree::Str("ackermann-a".into())),
            ("idempotency_key".into(), Tree::Str("wmr-test-1".into())),
        ]),
    );
    assert_eq!(env_rollout.exit().code(), 5);
    assert_eq!(env_rollout.refusal_code(), Some("FROB-REF-724"));
}

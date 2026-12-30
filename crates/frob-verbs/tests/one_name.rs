//! NJL-04: registry aliases and their staged replacement targets.

// The test reports clusters whose replacement is not yet due on stdout, for the e2e log.
#![allow(clippy::print_stdout)]

use std::collections::BTreeSet;

use frob_verbs::registry::{
    DUE_LATER, LintContext, LintError, LintReport, ParsedRegistry, RETIRED_VERBS, VERBS,
    lint_registry, lookup, lookup_retired_verb, lookup_tool, schema_file_name, tool_name,
};

const RETIRED: &str = r#"schema = "frob.verbs/1"
[[retired_name]]
name = "autopsy.fork"
use = ["run.fork"]
reason = "Replay owns forks."
"#;

fn row(name: &str, schemas: &str) -> String {
    let (cluster, verb) = name.split_once('.').unwrap();
    format!(
        r#"
[[verb]]
name = "{name}"
cluster = "{cluster}"
kind = "read"
tier = "S"
capabilities = []
public = true
input_schema = "frob.{schemas}.in/1"
output_schema = "frob.{schemas}.out/1"
refusals = []
idempotent = true
cost_model = "static: read"
first_milestone = "M0"
task_clusters = ["orient"]
examples = ["frob {cluster} {verb} --json"]
purpose = "Synthetic verb."
use_when = "Checking the alias lint."
owner = "frob-verbs"
"#
    )
}

fn lint(doc: &str) -> Result<LintReport, LintError> {
    let registry = ParsedRegistry::parse_toml(doc.as_bytes()).unwrap();
    let schemas = registry
        .verbs
        .iter()
        .flat_map(|entry| [&entry.input_schema, &entry.output_schema])
        .map(|id| (schema_file_name(id), br#"{"type":"object"}"#.to_vec()))
        .collect();
    lint_registry(
        &registry,
        &LintContext::with_embedded_refusals(schemas, None, false)?,
    )
}

#[test]
fn lint_retired_name() {
    let err = lint(&format!("{RETIRED}{}", row("autopsy.fork", "autopsy.fork"))).unwrap_err();
    assert_eq!(err.slug, "retired-name");
    assert_eq!(err.entry, "autopsy.fork");
    assert!(err.detail.contains("run.fork"));
}

#[test]
fn lint_same_schemas() {
    let err = lint(&format!(
        "{RETIRED}{}{}",
        row("design.check", "design.check"),
        row("design.verify", "design.check"),
    ))
    .unwrap_err();
    assert_eq!(err.slug, "same-schemas");
    assert!(err.detail.contains("design.check"));
}

#[test]
fn retired_targets_exist() {
    let report = lint(RETIRED).unwrap();
    assert!(
        report
            .warnings
            .iter()
            .any(|s| s.contains("not-due") && s.contains("`run`"))
    );
    // The first verb of a cluster does not wait for one that is due at a later milestone.
    let early = lint(&format!("{RETIRED}{}", row("run.show", "run.show"))).unwrap();
    assert!(
        early
            .warnings
            .iter()
            .any(|s| s.contains("not-due") && s.contains("`run.fork`; it is due at M2"))
    );
    let telemetry = RETIRED
        .replace("autopsy.fork", "autopsy.diverge")
        .replace("run.fork", "telemetry.divergence");
    let other = row("telemetry.summary", "telemetry.summary");
    let err = lint(&format!("{telemetry}{other}")).unwrap_err();
    assert_eq!(err.slug, "retired-target");
    assert!(err.to_string().contains("telemetry.divergence"));
    assert!(lint(&format!("{RETIRED}{}", row("run.fork", "run.fork"))).is_ok());
}

#[test]
fn mechanisms_have_one_name() {
    let mechanisms = [
        "mission.separate",
        "run.fork",
        "telemetry.divergence",
        "autopsy.intervene",
        "autopsy.attribute",
        "nemesis.audit",
        "nemesis.bound",
        "nemesis.hardset",
        "fidelity.modelform",
        "eval.rank-agreement",
        "eval.preanalyze",
        "prove.bundle",
        "prove.verify",
        "prove.list",
        "ground.ingest",
        "ground.identify",
        "ground.score",
        "foundry.size",
        "foundry.optimize",
        "foundry.check",
        "foundry.export",
        "opt.cascade",
        "solve.run",
        "mission.transport",
        "skill.transport",
        "telemetry.export-html",
    ];
    let clusters: BTreeSet<_> = VERBS.iter().map(|entry| entry.cluster).collect();
    let mut not_due = BTreeSet::new();
    for name in mechanisms {
        let (cluster, _) = name.split_once('.').unwrap();
        if DUE_LATER.iter().any(|(verb, _)| *verb == name) {
            assert!(lookup(name).is_none(), "`{name}` is still in DUE_LATER");
            not_due.insert(name);
        } else if clusters.contains(cluster) {
            assert!(
                lookup(name).is_some(),
                "missing `{name}` in active cluster `{cluster}`"
            );
        } else {
            not_due.insert(cluster);
        }
    }
    for name in not_due {
        println!("not-due: {name}");
    }
    for row in RETIRED_VERBS {
        assert!(lookup(row.name).is_none(), "retired CLI name {}", row.name);
        assert!(
            lookup_tool(&tool_name(row.name)).is_none(),
            "retired MCP name {}",
            row.name
        );
    }
}

#[test]
fn two_verbs_one_engine_allowed() {
    let doc = format!(
        "{RETIRED}{}{}{}{}",
        row("result.revalidate", "result.revalidate"),
        row("mission.revalidate", "mission.revalidate"),
        row("opt.cascade", "opt.cascade"),
        row("solve.run", "solve.run"),
    );
    assert!(lint(&doc).is_ok());
}

#[test]
#[cfg(feature = "handlers")]
fn lint_same_handler() {
    let mut table = frob_verbs::handlers::handler_table();
    table.check_one_name_per_handler().unwrap();
    let handler = table.get("doctor").unwrap().clone();
    table.register("doctor.alias", handler);
    let err = table.check_one_name_per_handler().unwrap_err();
    assert_eq!(err.slug, "same-handler");
    assert!(err.detail.contains("doctor"));
}

#[test]
fn telemetry_replacement_has_one_contract_on_both_surfaces() {
    use frob_verbs::envelope::{Schema, Tree};
    use frob_verbs::registry::{
        Kind, Milestone, Tier, lookup_input_schema, lookup_schema, parse_arguments,
    };

    let retired = lookup_retired_verb("autopsy.diverge").unwrap();
    assert_eq!(retired.use_instead, ["telemetry.divergence"]);
    let row = lookup(retired.use_instead[0]).unwrap();
    assert_eq!(lookup_tool("telemetry_divergence").unwrap().name, row.name);
    assert_eq!(row.kind, Kind::Read);
    assert_eq!(row.tier, Tier::S);
    assert_eq!(row.first_milestone, Milestone::M2);
    assert_eq!(row.task_clusters, ["runs", "repair"]);
    assert_eq!(row.capabilities.len(), 1);
    assert_eq!(row.capabilities[0].as_str(), "telemetry:read");
    assert!(row.idempotent && row.wait.is_none());
    assert!(row.cost_model.contains("job handle"));
    assert_eq!(
        row.all_refusals()
            .iter()
            .map(|r| r.code)
            .collect::<Vec<_>>(),
        [720, 723, 724, 802, 808, 840, 888, 894]
    );

    let input = Tree::parse(lookup_input_schema(row.name).unwrap().as_bytes()).unwrap();
    let schema = row.input_schema_with_common_fields().unwrap();
    let cmd =
        "r:19e2 r:5c11 --world 311 --mode tolerance --from 0 --to 7 --scales task --no-replay";
    let args = cmd
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let parsed = parse_arguments(&input, &row.common_properties(), &args).unwrap();
    schema.validate(&parsed).unwrap();
    assert!(parsed.same_value(&input.get("examples").unwrap().as_array().unwrap()[1]));
    for bad in [
        r#"{"a":"r:19e2"}"#,
        r#"{"a":"r:19e2","b":"r:5c11","mode":"midpoint"}"#,
        r#"{"a":"r:19e2","b":"r:5c11","sync_wait_ms":1}"#,
    ] {
        let invalid = Tree::parse(bad.as_bytes()).unwrap();
        assert!(schema.validate(&invalid).is_err());
    }
    let raw = lookup_schema(row.output_schema.as_str()).unwrap();
    let output = Tree::parse(raw.as_bytes()).unwrap();
    let example = &output.get("examples").unwrap().as_array().unwrap()[0];
    let report = Schema::compile_json(raw).unwrap();
    report.validate(example).unwrap();
    let mut fields = example.as_object().unwrap().to_vec();
    fields.retain(|(key, _)| key != "unresolved" && key != "first_state_divergence");
    for (tick, valid) in [(Tree::Null, true), (Tree::Num("3".to_owned()), false)] {
        let mut partial = fields.clone();
        let interval = Tree::parse(br#"[0,7]"#).unwrap();
        partial.push((
            "first_state_divergence".to_owned(),
            Tree::Obj(vec![
                ("resolution".to_owned(), Tree::Str("interval".to_owned())),
                ("tick".to_owned(), tick),
                ("interval".to_owned(), interval),
            ]),
        ));
        assert_eq!(report.validate(&Tree::Obj(partial)).is_ok(), valid);
    }
    row.envelope_schema().unwrap();
}

#[test]
#[cfg(feature = "handlers")]
fn divergence_without_a_search_executor_refuses_before_running() {
    use frob_verbs::dispatch::{Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request};
    use frob_verbs::envelope::{Tree, embedded_registry};
    use frob_verbs::registry::lookup_input_schema;

    let row = lookup("telemetry.divergence").unwrap();
    let table = frob_verbs::handlers::handler_table();
    assert!(table.get(row.name).is_none());
    let registry = embedded_registry().unwrap();
    let raw = lookup_input_schema(row.name).unwrap();
    let schema = InputSchema::compile_for(row, raw, registry).unwrap();
    let schemas = [(row.name.to_owned(), schema)].into();
    let dispatch = InProcess::new(Pipeline::new(vec![*row], schemas, registry.clone()), table);
    let args = Tree::parse(br#"{"a":"r:19e2","b":"r:5c11"}"#).unwrap();
    let request = Request::new(row.name, args);
    let (_, env) = dispatch
        .submit(&DispatchCx::new(), &request)
        .unwrap()
        .into_parts()
        .unwrap();
    assert_eq!(env.exit().code(), 5);
    assert_eq!(env.refusal_code(), Some("FROB-REF-724"));
}

#[test]
fn fidelity_rank_has_one_status() {
    assert_ne!(
        lookup("fidelity.rank").is_some(),
        lookup_retired_verb("fidelity.rank").is_some(),
    );
    assert_eq!(
        RETIRED_VERBS.len(),
        11 + usize::from(lookup_retired_verb("fidelity.rank").is_some())
    );
}

#[test]
fn retired_and_unknown_cli_refusals() {
    use frob_verbs::{
        dispatch::{Pipeline, Request},
        envelope::{Tree, embedded_registry},
    };

    let pipeline = Pipeline::new(
        VERBS.to_vec(),
        Default::default(),
        embedded_registry().unwrap().clone(),
    );
    for (name, prefix) in [
        ("autopsy.fork", Some("frob run fork <run>")),
        (
            "nemesis.show",
            Some("frob nemesis hardset --class <class> --json"),
        ),
        ("nosuch.verb", None),
    ] {
        let request = Request::new(name, Tree::Obj(vec![]));
        let answer = pipeline.validate_request(&request).unwrap().unwrap_err();
        assert_eq!(answer.refusal_code(), Some("FROB-REF-801"));
        assert_eq!(answer.exit().code(), 3);
        let repairs = answer
            .tree()
            .get("refusal")
            .and_then(|r| r.get("repairs"))
            .and_then(Tree::as_array)
            .unwrap();
        if let Some(prefix) = prefix {
            let action = repairs[0].get("action").and_then(Tree::as_str).unwrap();
            assert!(action.starts_with(prefix), "{action}");
            assert!(!action.contains("--action show"));
        } else {
            assert!(repairs.is_empty());
        }
    }
}

use super::*;
use crate::dispatch::{Dispatch, InProcess, InputSchema, Pipeline, Request, WireEnvelope};
use crate::envelope::{Outcome, Schema, embedded_registry};
use crate::envelope_meter::Meter;
use crate::registry::{lookup, lookup_schema};
use frob_chronicle::m0;

const VERB: &str = "control.symmetry";

fn pipeline() -> Pipeline {
    let entry = lookup(VERB).unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let input = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    Pipeline::new(
        vec![*entry],
        [(VERB.to_string(), input)].into(),
        refusals.clone(),
    )
}

fn submit(args: Tree) -> WireEnvelope {
    let store = std::env::temp_dir()
        .join(format!(
            "symmetry-submit-{}",
            m0::new_trace(m0::unix_ms()).unwrap()
        ))
        .join("ledger.db");
    let app = InProcess::new(pipeline(), crate::handlers::handler_table()).with_store_path(store);
    app.submit(&DispatchCx::new(), &Request::new(VERB, args))
        .unwrap()
        .into_parts()
        .unwrap()
        .1
}

fn events(task: &str) -> Tree {
    object([
        ("design", text("quad-odd-soles")),
        ("task", text(task)),
        ("events", text("landing")),
    ])
}

#[test]
fn metered_landing_admission_precedes_any_step() {
    let mut args = events("drop-landing");
    if let Tree::Obj(fields) = &mut args {
        fields.push(("budget".into(), object([("steps", num(255))])));
    }
    let answer = submit(args);
    assert_eq!(answer.refusal_code(), Some("FROB-REF-701"));
    for bad in [
        events("stand"),
        events("not-a-task"),
        object([
            ("design", text("quad-sym")),
            ("events", text("landing")),
            ("task", text("drop-landing")),
            ("scene", text("tilt-10deg")),
        ]),
    ] {
        let answer = submit(bad);
        assert_eq!(answer.refusal_code(), Some("FROB-REF-802"));
        assert_eq!(
            answer.tree().get("cost").unwrap().get("wall_ms"),
            Some(&num(0))
        );
    }
}

#[test]
fn actual_ledger_counts_the_steps_and_grazing_has_no_residual() {
    let meter = Meter::at(
        std::env::temp_dir()
            .join(format!(
                "symmetry-{}",
                m0::new_trace(m0::unix_ms()).unwrap()
            ))
            .join("ledger.db"),
    );
    let schema = lookup_schema("frob.control.symmetry.out/1").unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    for (task, status, steps) in [
        ("drop-landing", "pass", 256),
        ("graze-landing", "flagged", 0),
    ] {
        let req = pipeline()
            .prepare(&Request::new(VERB, events(task)))
            .unwrap()
            .unwrap();
        let env = query(&DispatchCx::new(), &req, meter.path()).unwrap();
        let Outcome::Completed { result, .. } = env.outcome() else {
            panic!("event read failed")
        };
        let body = result.tree();
        schema.validate(body).unwrap();
        assert_eq!(body.get("steps"), Some(&num(steps)));
        assert_eq!(
            body.get("use").unwrap().get("elements"),
            Some(&if steps > 0 {
                group(&[0, 2])
            } else {
                group(&[0])
            })
        );
        let rows = body.get("events").unwrap().as_array().unwrap();
        assert_eq!(rows.len(), 8);
        for row in rows {
            assert_eq!(row.get("source_law"), row.get("image_law"));
            assert_eq!(row.get("status"), Some(&text(status)));
            assert_eq!(row.get("residual").is_some(), steps != 0);
            if steps == 0 {
                assert_eq!(row.get("reason"), Some(&text("grazing")));
            }
        }
        assert_eq!(
            meter.snapshot().unwrap().get("worlds_stepped"),
            Some(&num(256))
        );
    }
}

#[test]
fn static_contexts_intersect_instead_of_licensing_a_mirror() {
    for (design, key, value, selected, stage, lost) in [
        (
            "quad-sym",
            "task",
            "stand",
            vec![0, 1, 2, 3],
            "gravity",
            vec![],
        ),
        (
            "quad-sym",
            "scene",
            "tilt-10deg",
            vec![0, 2],
            "gravity",
            vec![1, 3],
        ),
        (
            "quad-sym",
            "scene",
            "strip-left",
            vec![0, 2],
            "boundary",
            vec![1, 3],
        ),
        (
            "quad-sym",
            "twist_linear",
            "0.5 0 0",
            vec![0, 1],
            "twist",
            vec![2, 3],
        ),
        (
            "quad-sym",
            "twist_angular",
            "0 0 0.3",
            vec![0, 3],
            "twist",
            vec![1, 2],
        ),
        (
            "quad-sym",
            "mode",
            "FL RR",
            vec![0, 3],
            "contact",
            vec![1, 2],
        ),
        (
            "quad-front-lidar",
            "task",
            "stand",
            vec![0, 1],
            "gravity",
            vec![],
        ),
        (
            "quad-payload-left",
            "task",
            "stand",
            vec![0, 2],
            "gravity",
            vec![],
        ),
    ] {
        let answer = submit(object([("design", text(design)), (key, text(value))]));
        assert_eq!(answer.refusal_code(), None, "{}", answer.as_str());
        let result = answer.tree().get("result").unwrap();
        assert_eq!(
            result.get("use").unwrap().get("elements"),
            Some(&group(&selected))
        );
        let work = result.get("stabilizers").unwrap().get(stage).unwrap();
        assert_eq!(work.get("removed"), Some(&group(&lost)));
        assert!(result.get("events").is_none());
        if design != "quad-sym" {
            assert_eq!(
                result
                    .get("obs")
                    .unwrap()
                    .get("breakers")
                    .unwrap()
                    .as_array()
                    .unwrap()
                    .len(),
                2
            );
        }
    }
    let combo = submit(object([
        ("design", text("quad-sym")),
        ("mode", text("FL RR")),
        ("twist_linear", text("0.5 0 0")),
    ]));
    assert_eq!(
        combo
            .tree()
            .get("result")
            .unwrap()
            .get("use")
            .unwrap()
            .get("elements"),
        Some(&group(&[0]))
    );
    for (key, value) in [
        ("mode", "FL FL"),
        ("gravity", "0 0 0"),
        ("twist_linear", "0.0000001 0 0"),
    ] {
        let answer = submit(object([("design", text("quad-sym")), (key, text(value))]));
        assert_eq!(answer.refusal_code(), Some("FROB-REF-802"));
    }
}

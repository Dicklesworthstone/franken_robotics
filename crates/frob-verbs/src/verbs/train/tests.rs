use super::*;
use crate::{
    dispatch::{CommonArgs, InputSchema, Pipeline, Request as DispatchRequest, RunTier},
    envelope::{Outcome, Schema, embedded_registry},
    registry::{lookup, lookup_schema},
};

fn request(verb: &str, args: Tree) -> ResolvedRequest {
    let entry = lookup(verb).unwrap();
    let registry = embedded_registry().unwrap();
    let input = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(input).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, registry).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [(verb.to_owned(), schema)].into(),
        registry.clone(),
    );
    let mut req = DispatchRequest::new(verb, args);
    if verb == "train.start" {
        req = req.with_common(CommonArgs {
            idempotency_key: Some("eqn-test".into()),
            ..Default::default()
        });
    }
    let resolved = pipeline.prepare(&req).unwrap().unwrap();
    // A device-tier request would stop before the handler with no daemon
    // attached. Never infer admission just from a direct call to admit().
    assert_eq!(resolved.run_tier, RunTier::Cpu, "{verb}");
    resolved
}

fn dry(cohort: Cohort, group: Option<&str>) -> ResolvedRequest {
    let mut args = vec![
        ("design".into(), text(cohort.name())),
        ("task".into(), text("flat-velocity")),
        ("tying".into(), text("equivariant")),
        ("network".into(), text("mlp:64,64,32")),
        ("dry_run".into(), Tree::Bool(true)),
    ];
    if let Some(value) = group {
        args.push(("group".into(), text(value)));
    }
    request("train.start", Tree::Obj(args))
}

fn result(env: Envelope) -> Tree {
    let wire = Tree::parse(env.to_canonical().unwrap().as_bytes()).unwrap();
    let evidence = wire.get("evidence").unwrap();
    assert_eq!(
        evidence.get("origin"),
        Some(&Tree::Arr(vec![text("synthetic")]))
    );
    assert_eq!(evidence.get("reality"), Some(&text("no-claim")));
    assert!(matches!(env.outcome(), Outcome::Completed { .. }));
    let result = wire
        .get("result")
        .expect("completed response carries a result");
    let raw = lookup_schema(&format!("frob.{}.out/1", env.verb())).unwrap();
    let schema = Schema::compile(Tree::parse(raw.as_bytes()).unwrap()).unwrap();
    schema.validate(result).unwrap();
    result.clone()
}

#[cfg(feature = "frontier-equivariant")]
#[test]
fn equivariant_admission_counts_actual_actor_and_critic_blocks() {
    for (cohort, k, output_bias) in [(Cohort::Symmetric, 4, 3), (Cohort::FrontLidar, 2, 5)] {
        let report = result(admit(&dry(cohort, None)).unwrap());
        let hidden = 64 * 64 * k;
        assert_eq!(report.get("job_created"), Some(&Tree::Bool(false)));
        assert_eq!(report.get("obs").unwrap().get("order"), Some(&num(k)));
        assert_eq!(
            report.get("hidden_weights"),
            Some(&Tree::Arr(vec![num(hidden), num(hidden / 2)]))
        );
        assert_eq!(
            report.get("expanded_widths"),
            Some(&Tree::Arr(vec![num(64 * k), num(64 * k), num(32 * k)]))
        );
        let expected = 2 * (15 * 64 + hidden + hidden / 2 + 64 + 64 + 32) + 32 * 9 + output_bias;
        assert_eq!(report.get("free_parameters"), Some(&num(expected)));
    }
}

#[cfg(feature = "frontier-equivariant")]
#[test]
fn requested_mech_names_the_breaker_and_identity_offers_only_valid_repairs() {
    for (cohort, generator, field, order) in [
        (Cohort::FrontLidar, "m_fa", "/calibration/4", "2"),
        (Cohort::PayloadLeft, "m_lr", "/payload/0", "1"),
    ] {
        let Err(HandlerFault::Refused { code, fields }) = admit(&dry(cohort, Some("mech"))) else {
            panic!("excluded group was accepted")
        };
        assert_eq!(code, "FROB-REF-161");
        assert_eq!(fields.observed, "4");
        assert_eq!(fields.required, order);
        assert!(fields.message.contains(generator) && fields.message.contains(field));
        assert_eq!(fields.repairs[0].action, "Use --group obs");
        assert!(fields.repairs[1].action.contains("assert-symmetry"));
        assert!(fields.repairs[1].action.contains("metamorphic"));
    }
    let Err(HandlerFault::Refused { code, fields }) = admit(&dry(Cohort::PayloadLeft, None)) else {
        panic!("trivial tying accepted")
    };
    assert_eq!(code, "FROB-REF-598");
    assert_eq!(fields.pointer, "tying");
    assert_eq!(fields.observed, "obs order 1");
    assert_eq!(fields.required, "group of order at least 2");
    assert_eq!(fields.repairs.len(), 2);
    assert!(fields.repairs[0].action.ends_with("--tying none"));
    assert!(
        fields.repairs[1]
            .action
            .starts_with("frob analyze symmetry ")
    );
    assert!(fields.message.contains("tying-group-trivial"));
    assert!(
        fields.repairs[1]
            .detail
            .as_deref()
            .unwrap()
            .contains("asymmetry")
    );
}

#[cfg(not(feature = "frontier-equivariant"))]
#[test]
fn solid_build_cannot_admit_frontier_through_feature_unification() {
    assert!(matches!(
        admit(&dry(Cohort::Symmetric, None)),
        Err(HandlerFault::Refused { code, .. }) if code == "FROB-REF-724"
    ));
}

#[test]
fn planar_reports_recompute_typed_repairs_and_preserve_full_layouts() {
    for (cohort, order, rank_one) in [
        (Cohort::Symmetric, 4, 0),
        (Cohort::FrontLidar, 2, 2),
        (Cohort::PayloadLeft, 1, 2),
    ] {
        let req = request(
            "analyze.symmetry",
            object([("design", text(cohort.name())), ("near_rank", num(1))]),
        );
        let r = result(symmetry::report(&req).unwrap());
        let array = |k| r.get(k).unwrap().as_array().unwrap();
        assert_eq!(r.get("mech").unwrap().get("order"), Some(&num(4)));
        assert_eq!(array("representations").len(), order);
        assert_eq!(array("forced_ties").len(), order - 1);
        assert_eq!(array("breakers").len(), 4 - order);
        assert_eq!(array("near_symmetries").len(), rank_one);
        for map in array("representations") {
            for (space, n) in [("observations", 15), ("actions", 8)] {
                for key in ["roles", "signs", "permutation"] {
                    assert_eq!(
                        map.get(space)
                            .unwrap()
                            .get(key)
                            .unwrap()
                            .as_array()
                            .unwrap()
                            .len(),
                        n
                    );
                }
            }
        }
        for broken in array("breakers") {
            let images = broken
                .get("predicted_obs")
                .unwrap()
                .get("elements")
                .unwrap()
                .as_array()
                .unwrap();
            assert!(images.contains(broken.get("element").unwrap()));
        }
    }
}

#[test]
fn plain_admission_disallows_jobs_and_expansion_overflow() {
    assert!(widths("mlp:256,256", 4).is_ok());
    for s in ["mlp:", "mlp:2,0", "mlp:257", "mlp:1,-2", "equivariant:4"] {
        assert!(widths(s, 4).is_err());
    }
    let req = request(
        "train.start",
        object([
            ("design", text("quad-a")),
            ("task", text("flat-velocity")),
            ("dry_run", Tree::Bool(true)),
        ]),
    );
    let report = result(admit(&req).unwrap());
    assert_eq!(report.get("free_parameters"), Some(&num(41 * 24 + 9)));
    let req = request(
        "train.start",
        object([("design", text("quad-a")), ("task", text("flat-velocity"))]),
    );
    assert!(matches!(admit(&req),Err(HandlerFault::Refused{code,..}) if code=="FROB-REF-724"));
}

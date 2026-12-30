//! Robots that walk are tried out in `scripts/e2e/control_synth.sh`: in a debug build one drive takes a minute.
use super::*;
use crate::{
    dispatch::{AdmissionControl, CommonArgs, InputSchema, Pipeline, Request},
    envelope::{Outcome, Schema, embedded_registry},
    registry::{lookup, lookup_schema},
};
use frob_design::{Design, Family};
use std::{fs, path::PathBuf, sync::Arc};

const VERB: &str = "control.synth";
/// A box that nothing drives.
const CRATE: &str = r#"<mujoco><worldbody><body name="crate" pos="0 0 0.1"><freejoint/>
<geom type="box" size="0.1 0.1 0.1" mass="1"/></body></worldbody></mujoco>"#;

fn request(design: &str, more: &[(&str, Tree)]) -> ResolvedRequest {
    let entry = lookup(VERB).unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [(VERB.to_owned(), schema)].into(),
        refusals.clone(),
    );
    let mut members = vec![("design".to_owned(), text(design))];
    members.extend(more.iter().map(|(k, v)| ((*k).to_owned(), v.clone())));
    let request = Request::new(VERB, Tree::Obj(members)).with_common(CommonArgs {
        idempotency_key: Some("control-synth-test".to_owned()),
        ..Default::default()
    });
    pipeline.prepare(&request).unwrap().unwrap()
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("frob-synth-{}-{name}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let write = |file: &str, bytes: &[u8]| fs::write(dir.join(file), bytes).unwrap();
    let four = [("rear_left", "driven"), ("rear_right", "driven")];
    for (file, family, edits) in [
        ("cart.fbot", Family::Cart, &four[..]),
        ("fixed.fbot", Family::Cart, &[]),
        ("two.fbot", Family::Balancer, &[]),
    ] {
        let design = Design::new(family).unwrap().edited(edits).unwrap().0;
        write(file, design.canonical_bytes().unwrap().as_bytes());
    }
    write("crate.xml", CRATE.as_bytes());
    dir
}

/// The answer and its exit code, checked against the verb's own schema.
fn run(dir: &Path, cx: &DispatchCx, req: &ResolvedRequest) -> Result<(Tree, u8), HandlerFault> {
    let envelope = finish(cx, req, check(req, dir)?)?;
    let Outcome::Completed { result, completion } = envelope.outcome() else {
        panic!("not completed: {envelope:?}")
    };
    let entry = lookup(VERB).unwrap();
    let schema = lookup_schema(entry.output_schema.as_str()).unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    schema.validate(result.tree()).unwrap();
    Ok((result.tree().clone(), completion.exit().code()))
}

fn at<'a>(tree: &'a Tree, path: &[&str]) -> &'a Tree {
    path.iter().fold(tree, |t, key| {
        t.get(key).unwrap_or_else(|| panic!("no {key} in {t:?}"))
    })
}

fn skip() -> [(&'static str, Tree); 1] {
    [("limits", text("skip"))]
}

#[test]
fn a_cart_and_a_balancer_get_a_controller_that_arrives_and_the_same_one_twice() {
    let dir = folder("ok");
    let mut ids = Vec::new();
    for (file, class) in [("cart.fbot", "wheeled"), ("two.fbot", "balancing")] {
        let req = request(file, &skip());
        let once = || run(&dir, &DispatchCx::new(), &req).unwrap();
        let ((a, exit), (b, _)) = (once(), once());
        assert_eq!(exit, 0, "{file}: {a:?}");
        assert_eq!(at(&a, &["outcome"]).as_str(), Some(OK));
        assert_eq!(at(&a, &["class"]).as_str(), Some(class));
        assert_eq!(at(&a, &["trial", "arrived"]).as_bool(), Some(true));
        assert_eq!(at(&a, &["timing", "from"]).as_str(), Some("design"));
        assert_eq!(at(&a, &["limits"]), &Tree::Null);
        for same in ["digest", "controller_id"] {
            assert_eq!(at(&a, &[same]), at(&b, &[same]), "{file}");
        }
        ids.push(at(&a, &["controller_id"]).clone());
    }
    assert_ne!(ids[0], ids[1]);
}

/// Two driven wheels against two that neither turn sideways nor swivel: the turn they ask for does not happen.
#[test]
fn a_cart_whose_rear_wheels_are_fixed_cannot_steer_and_the_answer_says_so() {
    let (a, exit) = run(
        &folder("fixed"),
        &DispatchCx::new(),
        &request("fixed.fbot", &skip()),
    )
    .unwrap();
    assert_eq!(exit, 2);
    assert_eq!(at(&a, &["outcome"]).as_str(), Some(NOT));
    assert_eq!(at(&a, &["mode"]).as_str(), Some("heading"));
    assert_eq!(at(&a, &["controller_id"]), &Tree::Null);
}

#[test]
fn a_robot_without_a_rule_is_a_finding_and_with_require_a_refusal() {
    let dir = folder("none");
    let (answer, exit) = run(&dir, &DispatchCx::new(), &request("crate.xml", &skip())).unwrap();
    assert_eq!(exit, 2);
    assert_eq!(at(&answer, &["outcome"]).as_str(), Some(NOT));
    assert_eq!(at(&answer, &["note"]).as_str(), Some(NOTE));
    for null in ["controller_id", "controller", "trial", "limits"] {
        assert_eq!(at(&answer, &[null]), &Tree::Null, "{null}");
    }
    let reason = at(&answer, &["reason"]).as_str().unwrap().to_owned();
    assert!(!reason.is_empty());

    let [limits] = skip();
    let req = request("crate.xml", &[limits, ("require", Tree::Bool(true))]);
    match run(&dir, &DispatchCx::new(), &req) {
        Err(HandlerFault::Refused { code, .. }) => assert_eq!(code, "FROB-REF-421"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_cancelled_run_vouches_for_nothing() {
    let dir = folder("cancelled");
    let cancelled = DispatchCx::new();
    cancelled.cancel();
    // A run past its wall limit is refused as a whole, so this one stops while it can still answer.
    let limit = Arc::new(AdmissionControl::new(Instant::now() + TO_FINISH / 2));
    let nearly_over = DispatchCx::new().with_admission(limit);
    for cx in [cancelled, nearly_over] {
        let (answer, exit) = run(&dir, &cx, &request("cart.fbot", &[])).unwrap();
        assert_eq!(exit, 2);
        assert_eq!(at(&answer, &["status"]).as_str(), Some("cancelled"));
        assert_eq!(at(&answer, &["outcome"]).as_str(), Some(FAILED));
        assert_eq!(at(&answer, &["failure", "kind"]).as_str(), Some("budget"));
        assert_eq!(at(&answer, &["trial"]), &Tree::Null);
        assert_eq!(at(&answer, &["limits"]), &Tree::Null);
    }
}

#[test]
fn a_name_that_is_no_robot_file_is_refused() {
    let req = request("g1", &[]);
    match check(&req, Path::new(".")) {
        Err(HandlerFault::Refused { code, .. }) => assert_eq!(code, "FROB-REF-802"),
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("g1 is a name in the catalogue of sim.run, not a file"),
    }
}

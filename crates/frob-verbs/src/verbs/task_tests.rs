use super::*;
use crate::{
    dispatch::{CommonArgs, InputSchema, Pipeline, Request},
    envelope::{Outcome, Schema, embedded_registry},
    registry::{lookup, lookup_schema},
};
use std::{fs, path::PathBuf, time::SystemTime};

fn scratch(name: &str) -> PathBuf {
    let since = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("frob-task-{name}-{since}"));
    fs::create_dir(&dir).unwrap();
    dir
}

/// Asks through the schema of the verb, and checks the answer against the other one. Returns it with its exit code.
fn ask(root: &Path, verb: &str, args: &str) -> Result<(Tree, u8), HandlerFault> {
    let entry = lookup(verb).unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [(verb.to_owned(), schema)].into(),
        refusals.clone(),
    );
    let request = Request::new(verb, Tree::parse(args.as_bytes()).unwrap());
    let request = request.with_common(CommonArgs::default());
    let request = pipeline.prepare(&request).unwrap().unwrap();
    let envelope = match verb {
        "task.new" => new_at(&request, root)?,
        _ => check_at(&request, root)?,
    };
    let Outcome::Completed { result, completion } = envelope.outcome() else {
        panic!("not completed: {envelope:?}")
    };
    let schema = lookup_schema(entry.output_schema.as_str()).unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    schema.validate(result.tree()).unwrap();
    Ok((result.tree().clone(), completion.exit().code()))
}

fn string<'a>(tree: &'a Tree, name: &str) -> &'a str {
    tree.get(name).and_then(Tree::as_str).unwrap()
}

fn codes(answer: &Tree) -> Vec<(&str, &str)> {
    let findings = answer.get("findings").and_then(Tree::as_array).unwrap();
    findings
        .iter()
        .map(|finding| (string(finding, "code"), string(finding, "field")))
        .collect()
}

#[test]
fn every_template_becomes_a_file_that_the_check_reads_back() {
    let dir = scratch("new");
    for template in template::TEMPLATES {
        let name = template.name;
        let args = format!(r#"{{"template":"{name}","out":"{name}.ftask"}}"#);
        let (made, exit) = ask(&dir, "task.new", &args).unwrap();
        assert_eq!(exit, 0, "{name}");
        let file = fs::read(dir.join(format!("{name}.ftask"))).unwrap();
        let document = made.get("document").unwrap().to_canonical().unwrap();
        assert_eq!(document.as_bytes(), file, "{name}");
        let (read, exit) =
            ask(&dir, "task.check", &format!(r#"{{"task":"{name}.ftask"}}"#)).unwrap();
        for member in ["task_id", "run_id", "horizon_s", "course", "requirements"] {
            assert_eq!(read.get(member), made.get(member), "{name}: {member}");
        }
        // Every requirement has somebody who measures it, the charge of the battery included.
        assert_eq!((codes(&read), exit), (vec![], 0), "{name}");
    }
    let course = |name: &str| {
        let args = format!(r#"{{"task":"{name}.ftask"}}"#);
        let (answer, _) = ask(&dir, "task.check", &args).unwrap();
        string(&answer, "course").to_owned()
    };
    assert_eq!(course("cross-lip"), "to-the-goal");
    assert_eq!(course("follow-path"), "path");
    assert_eq!(course("stand-on-slope"), "stands");
}

#[test]
fn a_template_takes_other_values_and_two_studies_of_one_mission_run_the_same() {
    let dir = scratch("set");
    let new = |set: &str, out: &str| {
        let args = format!(r#"{{"template":"cross-lip","set":[{set}],"out":"{out}"}}"#);
        ask(&dir, "task.new", &args)
    };
    let (usual, _) = new("", "a.ftask").unwrap();
    let (higher, _) = new(r#""lip=20mm""#, "b.ftask").unwrap();
    let world = higher.get("document").and_then(|d| d.get("world")).unwrap();
    assert_eq!(string(world, "lip"), "20mm");
    assert_ne!(string(&usual, "run_id"), string(&higher, "run_id"));

    let file = fs::read_to_string(dir.join("a.ftask")).unwrap();
    let study = file.replacen('{', r#"{"study":{"target_rate":0.9},"#, 1);
    fs::write(dir.join("c.ftask"), study).unwrap();
    let (asked, _) = ask(&dir, "task.check", r#"{"task":"c.ftask"}"#).unwrap();
    assert_ne!(string(&usual, "task_id"), string(&asked, "task_id"));
    assert_eq!(string(&usual, "run_id"), string(&asked, "run_id"));

    // The same request finds its file again, and another mission does not take its place.
    new("", "a.ftask").unwrap();
    assert!(new(r#""lip=21mm""#, "a.ftask").is_err());
}

#[test]
fn a_mission_that_no_run_can_judge_is_found_before_a_run() {
    let dir = scratch("check");
    let header = r#""schema":"frob.task/1","execution_authorized":false,"hardware_safety_signoff":false,
"sim_to_real_certified":false,"name":"test","clock_num_hz":50,"horizon_ticks":25"#;
    let row = |name: &str, channel: &str, bound: &str| {
        format!(
            r#"{{"name":"{name}","channel":"{channel}","comparator":">=","threshold":"{bound}","scale":"{bound}"}}"#
        )
    };
    let check = |requirement: &str, world: &str| {
        let file = format!(r#"{{{header},"requirements":[{requirement}],"world":{{{world}}}}}"#);
        fs::write(dir.join("m.ftask"), file).unwrap();
        ask(&dir, "task.check", r#"{"task":"m.ftask"}"#)
    };
    let flat = r#""family":"flat","friction":"0.8""#;
    let moved = row("far", "body.moved", "1m");
    let (sound, exit) = check(&moved, flat).unwrap();
    assert_eq!((codes(&sound), exit), (vec![], 0));

    // No tilt is above half a turn, and the run ends before a second.
    for (channel, bound) in [("body.tilt", "181deg"), ("time", "1s")] {
        let (answer, exit) = check(&row("never", channel, bound), flat).unwrap();
        assert_eq!(exit, 2, "{channel}");
        assert_eq!(
            codes(&answer),
            [("judges-nothing", "requirements.1")],
            "{channel}"
        );
    }
    let start = |start: &str| format!(r#"{flat},"start":{{{start}}}"#);
    for (world, field) in [
        (String::new(), "world.family"),
        (start(r#""moving":true"#), "world.start.moving"),
        (start(r#""roll_on":false"#), "world.start.roll_on"),
    ] {
        let (answer, exit) = check(&moved, &world).unwrap();
        assert_eq!((codes(&answer), exit), (vec![("cannot-run", field)], 2));
    }
}

#[test]
fn what_is_no_mission_is_refused_by_its_argument_and_its_field() {
    let dir = scratch("refuse");
    #[track_caller]
    fn refused(answer: Result<(Tree, u8), HandlerFault>) -> (String, String, String) {
        match answer {
            Err(HandlerFault::Refused { code, fields }) => {
                assert_eq!(code, "FROB-REF-802");
                assert!(!fields.repairs.is_empty() && !fields.required.is_empty());
                (fields.pointer, fields.observed, fields.required)
            }
            other => panic!("not refused: {other:?}"),
        }
    }
    let new = |set: &str| {
        let args = format!(r#"{{"template":"cross-lip","set":["{set}"],"out":"m.ftask"}}"#);
        refused(ask(&dir, "task.new", &args))
    };
    for (set, field) in [
        // A lip as high as the radius of its edge has no upright face.
        ("lip=2mm", "world.edge_radius: 2mm"),
        ("lip=14", "world.lip: 14"),
        ("lipp=14mm", "world.lipp: "),
        ("family=flat", "world.family: "),
        ("lip", "lip"),
    ] {
        let (pointer, observed, _required) = new(set);
        assert_eq!(pointer, "/set", "{set}");
        assert!(observed.starts_with(field), "{set}: {observed}");
    }
    assert!(!dir.join("m.ftask").exists());

    fs::write(dir.join("old.ftask"), "{}").unwrap();
    let (pointer, observed, _) = refused(ask(&dir, "task.check", r#"{"task":"old.ftask"}"#));
    assert_eq!(pointer, "/task");
    assert!(observed.contains("schema"), "{observed}");
}

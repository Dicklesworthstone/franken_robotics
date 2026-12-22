use std::path::PathBuf;

use super::*;
use crate::dispatch::{CommonArgs, InputSchema, Pipeline, Request};
use crate::envelope::{Outcome, Schema, embedded_registry};
use crate::registry::{lookup, lookup_schema};

const QUADRUPED_XML: &str = include_str!("../../../../frob-fsim/assets/quadruped12.xml");
const QUADRUPED_URDF: &str = include_str!("../../../../frob-fsim/assets/quadruped12.urdf");

fn request(args: &[(&str, &str)], key: Option<&str>) -> ResolvedRequest {
    let entry = lookup("sim.run").unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [("sim.run".to_owned(), schema)].into(),
        refusals.clone(),
    );
    let mut members = vec![("tier".to_owned(), text("referee"))];
    members.extend(args.iter().map(|(k, v)| ((*k).to_owned(), text(v))));
    let request = Request::new("sim.run", Tree::Obj(members)).with_common(CommonArgs {
        idempotency_key: key.map(str::to_owned),
        ..Default::default()
    });
    pipeline.prepare(&request).unwrap().unwrap()
}

/// A new directory for a ledger and robot files.
fn scratch() -> PathBuf {
    let trace = m0::new_trace(m0::unix_ms()).unwrap();
    let dir = std::env::temp_dir().join(format!("frob-rc201-{trace}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn try_run(dir: &Path, args: &[(&str, &str)]) -> Result<Envelope, HandlerFault> {
    let request = request(args, None);
    execute_at(&DispatchCx::new(), &request, &dir.join("ledger.db"), dir)
}

fn result(envelope: &Envelope) -> &Tree {
    let Outcome::Completed { result, .. } = envelope.outcome() else {
        panic!("not completed: {envelope:?}")
    };
    result.tree()
}

fn at<'a>(tree: &'a Tree, path: &str) -> &'a Tree {
    path.split('/').fold(tree, |t, key| {
        t.get(key).unwrap_or_else(|| panic!("no {key} in {path}"))
    })
}

fn number(tree: &Tree, path: &str) -> f64 {
    let Tree::Num(n) = at(tree, path) else {
        panic!("{path} is not a number")
    };
    n.parse().unwrap()
}

fn string<'a>(tree: &'a Tree, path: &str) -> &'a str {
    at(tree, path).as_str().unwrap()
}

/// Code, pointer, observed value and message of a refusal.
fn refusal(outcome: Result<Envelope, HandlerFault>) -> (String, String, String, String) {
    match outcome {
        Err(HandlerFault::Refused { code, fields }) => {
            (code, fields.pointer, fields.observed, fields.message)
        }
        other => panic!("not refused: {other:?}"),
    }
}

fn assert_stands(result: &Tree) {
    let share = number(result, "scene/support/share_of_weight");
    let rise = number(result, "scene/base/rise_m");
    assert!((share - 1.0).abs() < 0.01, "the floor carries {share}");
    assert!(rise.abs() < 0.02, "the base rose by {rise} m");
    assert!(number(result, "scene/contacts/end") >= 4.0);
}

#[test]
fn g1_stands_on_the_floor_and_the_answer_fits_its_schema() {
    let dir = scratch();
    let args = [("design", "g1"), ("scene", "flat"), ("hold", "home")];
    let envelope = try_run(&dir, &args).unwrap();
    let result = result(&envelope);
    assert_stands(result);
    assert_eq!(envelope.exit().code(), 0);
    assert_eq!(string(result, "scene/cone"), "elliptic");
    let profile = frob_fsim::referee::profile::ContactProfile::default_profile();
    assert_eq!(string(result, "scene/contact_profile/name"), profile.name);
    assert_eq!(
        string(result, "scene/contact_profile/digest"),
        profile.digest()
    );
    assert_eq!(string(result, "scene/base/link"), "pelvis");
    let entry = lookup("sim.run").unwrap();
    let schema = lookup_schema(entry.output_schema.as_str()).unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    schema.validate(result).unwrap();
}

#[test]
fn control_a_g1_that_holds_nothing_falls() {
    let args = [("design", "g1"), ("scene", "flat")];
    let envelope = try_run(&scratch(), &args).unwrap();
    let rise = number(result(&envelope), "scene/base/rise_m");
    assert!(rise < -0.3, "the pelvis rose by {rise} m");
}

#[test]
fn a_quadruped_stands_from_the_catalog_from_mjcf_and_from_urdf() {
    let dir = scratch();
    fs::write(dir.join("robot.xml"), QUADRUPED_XML).unwrap();
    fs::write(dir.join("robot.urdf"), QUADRUPED_URDF).unwrap();
    let catalog = try_run(&dir, &[("design", "quadruped-12"), ("hold", "home")]).unwrap();
    let mjcf = try_run(&dir, &[("design", "./robot.xml"), ("hold", "home")]).unwrap();
    let pose: Vec<String> = ["FL", "FR", "RL", "RR"]
        .iter()
        .map(|leg| format!("{leg}_hip=0,{leg}_thigh=0.8,{leg}_calf=-1.6"))
        .collect();
    let pose = pose.join(",");
    let args = [
        ("design", "robot.urdf"),
        ("scene", "flat"),
        ("hold", pose.as_str()),
    ];
    let urdf = try_run(&dir, &args).unwrap();
    for envelope in [&catalog, &mjcf, &urdf] {
        assert_stands(result(envelope));
    }
    // The catalog robot is the same file, so it moves the same way under another name.
    let digest = |e| string(result(e), "final_state_digest").to_owned();
    assert_eq!(digest(&catalog), digest(&mjcf));
    assert_ne!(
        string(result(&catalog), "run"),
        string(result(&mjcf), "run")
    );
    assert!(string(result(&mjcf), "scene/design").starts_with("file:"));
}

#[test]
fn a_repeated_run_is_reproduced_and_a_repeated_key_is_replayed() {
    let dir = scratch();
    let args = [
        ("design", "quadruped-12"),
        ("hold", "home"),
        ("seconds", "0.6"),
    ];
    let first = try_run(&dir, &args).unwrap();
    let second = try_run(&dir, &args).unwrap();
    assert_eq!(at(result(&first), "reproduced"), &Tree::Bool(false));
    assert_eq!(at(result(&second), "reproduced"), &Tree::Bool(true));
    assert_eq!(at(result(&first), "chunks"), at(result(&second), "chunks"));
    assert_eq!(at(result(&first), "scene"), at(result(&second), "scene"));

    let keyed = |key| {
        let request = request(&args, Some(key));
        execute_at(&DispatchCx::new(), &request, &dir.join("ledger.db"), &dir).unwrap()
    };
    let trace = |e: &Envelope| string(result(e), "trace").to_owned();
    assert_eq!(trace(&keyed("a")), trace(&keyed("a")));
    assert_ne!(trace(&keyed("a")), trace(&keyed("b")));
}

/// Whatever decides the motion decides the run's identity.
#[test]
fn a_changed_file_pose_or_length_is_another_run() {
    let dir = scratch();
    let heavier = QUADRUPED_XML.replacen("timestep=\"0.002\"", "timestep=\"0.001\"", 1);
    assert_ne!(heavier, QUADRUPED_XML);
    fs::write(dir.join("a.xml"), QUADRUPED_XML).unwrap();
    fs::write(dir.join("b.xml"), heavier).unwrap();
    let mut runs = std::collections::BTreeSet::new();
    for args in [
        [("design", "a.xml"), ("seconds", "0.1"), ("seed", "0")].as_slice(),
        &[("design", "b.xml"), ("seconds", "0.1")],
        &[("design", "a.xml"), ("seconds", "0.2")],
        &[("design", "a.xml"), ("seconds", "0.1"), ("seed", "1")],
        &[("design", "a.xml"), ("seconds", "0.1"), ("hold", "home")],
    ] {
        let envelope = try_run(&dir, args).unwrap();
        runs.insert(string(result(&envelope), "run").to_owned());
    }
    assert_eq!(runs.len(), 5);
}

#[test]
fn a_cancelled_run_says_so_and_is_no_reference_for_later_ones() {
    let dir = scratch();
    let args = [("design", "quadruped-12"), ("hold", "home")];
    let cancelled = DispatchCx::new();
    cancelled.cancel();
    let ledger = dir.join("ledger.db");
    let first = execute_at(&cancelled, &request(&args, None), &ledger, &dir).unwrap();
    assert_eq!(string(result(&first), "outcome"), "cancelled");
    assert_eq!(number(result(&first), "steps"), 256.0);
    assert_eq!(first.exit().code(), 2);
    let second = try_run(&dir, &args).unwrap();
    assert_eq!(string(result(&second), "outcome"), "completed");
    assert_eq!(at(result(&second), "reproduced"), &Tree::Bool(false));
}

#[test]
fn paths_outside_the_working_directory_are_refused_without_naming_the_host() {
    let dir = scratch();
    fs::create_dir(dir.join("folder.xml")).unwrap();
    fs::create_dir(dir.join("inner")).unwrap();
    fs::write(dir.join("robot.xml"), QUADRUPED_XML).unwrap();
    std::os::unix::fs::symlink(dir.join("robot.xml"), dir.join("link.xml")).unwrap();
    std::os::unix::fs::symlink(&dir, dir.join("inner/up")).unwrap();
    let absolute = dir.join("robot.xml").display().to_string();
    let long = format!("{}.xml", "a".repeat(MAX_PATH_BYTES));
    for (path, observed) in [
        (absolute.as_str(), "absolute"),
        ("inner/../robot.xml", "parent-component"),
        ("link.xml", "symlink-escape"),
        ("inner/up/robot.xml", "symlink-escape"),
        ("folder.xml", "not-regular"),
        ("a\\b.xml", "backslash"),
        ("a\nb.xml", "control-character"),
        (long.as_str(), "too-long"),
    ] {
        let (code, pointer, got, message) = refusal(try_run(&dir, &[("design", path)]));
        assert_eq!(code, "FROB-REF-734", "{path}");
        assert_eq!((pointer.as_str(), got.as_str()), ("/design", observed));
        assert!(!message.contains(&*dir.to_string_lossy()));
    }
    assert!(!dir.join("ledger.db").exists());
}

#[test]
fn what_cannot_run_is_refused_by_the_argument_that_caused_it() {
    let dir = scratch();
    let big = " ".repeat(MAX_FILE_BYTES as usize + 1);
    // Two height fields: the engine cannot collide them, and says so only in a counter.
    let field = r#"<geom type="hfield" hfield="h"/>"#;
    let fields = format!(
        r#"<mujoco><asset><hfield name="h" nrow="2" ncol="2" size="1 1 0.1 0.1" elevation="0 0 0 0"/></asset>
           <worldbody>{field}<body name="b" pos="0 0 0.05"><freejoint/><inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/>{field}</body></worldbody></mujoco>"#
    );
    for (name, content) in [
        ("robot.urdf", QUADRUPED_URDF),
        ("broken.xml", "<mujoco><worldbody>"),
        ("big.xml", &big),
        ("fields.xml", &fields),
    ] {
        fs::write(dir.join(name), content).unwrap();
    }
    fs::write(dir.join("binary.xml"), [0xff, 0xfe]).unwrap();
    for (args, pointer, part) in [
        (
            [("design", "missing.xml"), ("seconds", "1")],
            "/design",
            "readable",
        ),
        ([("design", "broken.xml"), ("seconds", "1")], "/design", ""),
        (
            [("design", "big.xml"), ("seconds", "1")],
            "/design",
            "bytes",
        ),
        (
            [("design", "binary.xml"), ("seconds", "1")],
            "/design",
            "XML",
        ),
        (
            [("design", "fields.xml"), ("seconds", "1")],
            "/design",
            "step 1 of 500",
        ),
        (
            [("design", "robot.urdf"), ("seconds", "0.0011")],
            "/seconds",
            "1/500",
        ),
        (
            [("design", "robot.urdf"), ("hold", "home")],
            "/hold",
            "joint=value",
        ),
        (
            [("design", "robot.urdf"), ("hold", "FL_hip=9")],
            "/hold",
            "FL_hip",
        ),
        ([("design", "robot.urdf"), ("hold", "no=0")], "/hold", "no"),
        (
            [("design", "robot.urdf"), ("hold", "FL_hip=0,FL_hip=0")],
            "/hold",
            "once",
        ),
        (
            [("design", "robot.urdf"), ("hold", "FL_hip=nan")],
            "/hold",
            "pairs",
        ),
        (
            [("design", "quadruped-12"), ("hold", "FL_hip=0")],
            "/hold",
            "home",
        ),
        (
            [("design", "quadruped-12"), ("scene", "flat")],
            "/scene",
            "own floor",
        ),
    ] {
        let (code, got, _, message) = refusal(try_run(&dir, &args));
        assert_eq!(
            (code.as_str(), got.as_str()),
            ("FROB-REF-802", pointer),
            "{args:?}"
        );
        assert!(message.contains(part), "{args:?}: {message}");
    }
}

#[test]
fn a_refusal_for_size_names_the_need_and_the_limit() {
    let kind = RefereeRefusalKind::Capacity {
        what: "bodies",
        observed: 65_536,
        required: 70_000,
    };
    let HandlerFault::Refused { fields, .. } =
        fault("design", &RefereeRefusal::new(kind, "too many"))
    else {
        panic!("not a refusal")
    };
    assert_eq!(
        (&*fields.observed, &*fields.required, &*fields.unit),
        ("70000", "at most 65536", "bodies")
    );
}

#[test]
fn a_turned_body_sees_up_turned_the_other_way() {
    // A quarter turn about x takes the body's y axis to world z.
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let up = into_body([half, half, 0.0, 0.0], [0.0, 0.0, 1.0]);
    for (got, expected) in up.into_iter().zip([0.0, 1.0, 0.0]) {
        assert!((got - expected).abs() < 1e-15, "{up:?}");
    }
}

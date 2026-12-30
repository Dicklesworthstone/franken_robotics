use std::path::PathBuf;

use frob_core::addr::WorldAddr;
use frob_fsim::referee::batch::Randomization;
use frob_fsim::referee::scene::document::Source;

use super::*;
use crate::dispatch::{CommonArgs, InputSchema, Pipeline, Request};
use crate::envelope::{Outcome, Schema, embedded_registry};
use crate::registry::{lookup, lookup_schema};

const QUADRUPED_XML: &str = include_str!("../../../../frob-fsim/assets/quadruped12.xml");
const QUADRUPED_URDF: &str = include_str!("../../../../frob-fsim/assets/quadruped12.urdf");
const SLIDER: &str = include_str!("../../../tests/fixtures/slider.xml");

fn request(args: &[(&str, &str)], key: Option<&str>) -> ResolvedRequest {
    let mut members = vec![("tier".to_owned(), text("referee"))];
    members.extend(args.iter().map(|(k, v)| ((*k).to_owned(), text(v))));
    resolved(Tree::Obj(members), key)
}

pub(in crate::handlers::sim_run) fn resolved(args: Tree, key: Option<&str>) -> ResolvedRequest {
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
    let request = Request::new("sim.run", args).with_common(CommonArgs {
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

#[track_caller]
pub(in crate::handlers::sim_run) fn result(envelope: &Envelope) -> &Tree {
    match envelope.outcome() {
        Outcome::Completed { result, .. } => Ok(result.tree()),
        other => Err(other),
    }
    .expect("expected a completed scene")
}

#[track_caller]
fn at<'a>(tree: &'a Tree, path: &str) -> &'a Tree {
    path.split('/')
        .try_fold(tree, |t, key| t.get(key).ok_or((key, path)))
        .expect("missing response member")
}

#[track_caller]
fn number(tree: &Tree, path: &str) -> f64 {
    at(tree, path)
        .as_f64()
        .ok_or(path)
        .expect("expected a finite number")
}

#[track_caller]
fn string<'a>(tree: &'a Tree, path: &str) -> &'a str {
    at(tree, path).as_str().ok_or(path).expect("expected text")
}

/// Code, pointer, observed value and message of a refusal.
#[track_caller]
pub(in crate::handlers::sim_run) fn refusal(
    outcome: Result<Envelope, HandlerFault>,
) -> (String, String, String, String) {
    match outcome.expect_err("expected the scene to be refused") {
        HandlerFault::Refused { code, fields } => {
            Ok((code, fields.pointer, fields.observed, fields.message))
        }
        other => Err(other),
    }
    .expect("expected a typed refusal")
}

fn assert_stands(result: &Tree) {
    let share = number(result, "scene/support/share_of_weight");
    let rise = number(result, "scene/base/rise_m");
    assert!((share - 1.0).abs() < 0.01, "the floor carries {share}");
    assert!(rise.abs() < 0.02, "the base rose by {rise} m");
    assert!(number(result, "scene/contacts/end") >= 4.0);
}

fn check_floor(result: &Tree, asked: f64, least: f64, most: f64, source: &str) {
    let ground = at(result, "scene/ground");
    assert_eq!(number(ground, "friction"), asked);
    assert_eq!(number(ground, "solved_friction/least"), least);
    assert_eq!(number(ground, "solved_friction/most"), most);
    assert_eq!(string(ground, "decided_by"), source);
}

#[test]
fn the_requested_floor_sets_the_stopping_distance_unless_the_robot_wins() {
    let dir = scratch();
    fs::write(dir.join("slider.xml"), SLIDER).unwrap();
    let rubber = SLIDER.replace(
        "<geom ",
        r#"<geom priority="2" friction="0.5 0.005 0.0001" "#,
    );
    fs::write(dir.join("rubber.xml"), rubber).unwrap();
    for (file, scene, asked, actual, source) in [
        ("slider.xml", "flat:0.2", 0.2, 0.2, "floor"),
        ("slider.xml", "flat:0.4", 0.4, 0.4, "floor"),
        ("slider.xml", "flat", 0.8, 0.8, "floor"),
        ("rubber.xml", "flat", 0.8, 0.5, "robot"),
    ] {
        let args = [
            ("design", file),
            ("scene", scene),
            ("hold", "home"),
            ("seconds", "1.5"),
        ];
        let answer = try_run(&dir, &args).unwrap();
        let result = result(&answer);
        let distance = number(result, "scene/base/displacement_xy_m");
        let expected = 2.0 * 2.0 / (2.0 * actual * 9.81);
        assert!(
            (distance / expected - 1.0).abs() < 0.02,
            "{file} {scene} travelled {distance} m, expected {expected} m"
        );
        check_floor(result, asked, actual, actual, source);
        assert!(
            at(result, "recorded_command")
                .as_array()
                .unwrap()
                .windows(2)
                .any(|a| a == [text("--scene"), text(scene)])
        );
    }
}

#[test]
fn floor_contacts_report_mixed_priorities_and_each_replaced_impedance() {
    let dir = scratch();
    let xml = r#"<mujoco><worldbody><body name="foot"><freejoint/>
        <geom name="heel" pos="-0.2 0 0" type="sphere" size="0.05" mass="1"
              solimp="0.2 0.8 0.01 0.5 2"/>
        <geom name="pad" type="sphere" size="0.05" mass="1" solimp="0.3 0.9 0.02 0.5 2"/>
        <geom name="toe" pos="0.2 0 0" type="sphere" size="0.05" mass="1"
              priority="2" friction="0.5 0 0" solimp="0.4 0.9 0.01 0.5 2"/>
      </body></worldbody></mujoco>"#;
    fs::write(dir.join("foot.xml"), xml).unwrap();
    let args = [
        ("design", "foot.xml"),
        ("scene", "flat"),
        ("seconds", "0.1"),
    ];
    let answer = try_run(&dir, &args).unwrap();
    let result = result(&answer);
    check_floor(result, 0.8, 0.5, 0.8, "both");
    let losses: std::collections::BTreeMap<_, _> = at(result, "import_loss")
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| string(n, "kind") == "floor-solimp")
        .map(|n| (string(n, "item"), string(n, "detail")))
        .collect();
    assert_eq!(losses.len(), 2);
    assert!(losses["heel"].contains("0.2 0.8 0.01"));
    assert!(losses["pad"].contains("0.3 0.9 0.02"));
}

#[test]
fn a_floor_without_contacts_does_not_claim_a_solved_coefficient() {
    let dir = scratch();
    let xml = SLIDER.replace("<geom ", r#"<geom contype="2" conaffinity="2" "#);
    fs::write(dir.join("masked.xml"), xml).unwrap();
    let args = [
        ("design", "masked.xml"),
        ("scene", "flat:0.4"),
        ("seconds", "0.1"),
    ];
    let answer = try_run(&dir, &args).unwrap();
    let result = result(&answer);
    assert_eq!(number(result, "scene/contacts/most"), 0.0);
    assert_eq!(number(result, "scene/ground/friction"), 0.4);
    assert_eq!(at(result, "scene/ground/solved_friction"), &Tree::Null);
    assert_eq!(at(result, "scene/ground/decided_by"), &Tree::Null);
    let entry = lookup("sim.run").unwrap();
    let schema = lookup_schema(entry.output_schema.as_str()).unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    schema.validate(result).unwrap();
}

#[test]
fn out_of_range_floor_friction_is_refused_before_the_ledger_opens() {
    let dir = scratch();
    for scene in [
        format!("flat:1{}", "0".repeat(310)),
        format!("flat:0.{}1", "0".repeat(330)),
    ] {
        let args = [("design", "g1"), ("scene", &scene[..])];
        let (code, pointer, observed, message) = refusal(try_run(&dir, &args));
        assert_eq!(code, "FROB-REF-802");
        assert_eq!(pointer, "/scene");
        assert_eq!(observed, scene);
        assert!(message.contains("finite"));
        assert!(!dir.join("ledger.db").exists());
    }
}

#[test]
fn g1_stands_on_the_floor_and_the_answer_fits_its_schema() {
    let dir = scratch();
    let args = [("design", "g1"), ("scene", "flat"), ("hold", "home")];
    let envelope = try_run(&dir, &args).unwrap();
    let result = result(&envelope);
    assert_stands(result);
    check_floor(result, 0.8, 0.8, 0.8, "floor");
    assert_eq!(envelope.exit().code(), 0);
    assert_eq!(string(result, "scene/cone"), "elliptic");
    let profile = frob_fsim::referee::profile::ContactProfile::default_profile();
    assert_eq!(string(result, "scene/contact_profile/name"), profile.name);
    assert_eq!(
        string(result, "scene/contact_profile/digest"),
        profile.digest()
    );
    let row = frob_fsim::referee::profile::ContactProfiles::builtin().default_row();
    let listed = |path: &str| -> Vec<String> {
        at(result, path)
            .as_array()
            .expect("an array")
            .iter()
            .map(|t| t.as_str().expect("text").to_owned())
            .collect()
    };
    assert_eq!(
        listed("scene/contact_profile/failing_laws"),
        row.failing_laws
    );
    assert_eq!(listed("scene/contact_profile/defects"), row.defects);
    assert_eq!(string(result, "scene/base/link"), "pelvis");
    let entry = lookup("sim.run").unwrap();
    let schema = lookup_schema(entry.output_schema.as_str()).unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    schema.validate(result).unwrap();
}

/// `--contact-profile` (RC2-12, acceptance 5): `sim run` names no laws, so any registry profile
/// runs. The answer names the one solved with, with its digest, failing laws and defects, and the
/// run is another one than under the default.
#[test]
fn a_named_contact_profile_is_solved_with_and_named_in_the_answer() {
    let dir = scratch();
    fs::write(dir.join("slider.xml"), SLIDER).unwrap();
    let registry = ContactProfiles::builtin();
    let named = registry
        .profiles
        .iter()
        .rev()
        .find(|row| row.profile.name != registry.default)
        .expect("a registry profile other than the default");
    let unnamed = [
        ("design", "slider.xml"),
        ("scene", "flat:0.4"),
        ("seconds", "0.1"),
    ];
    let mut args = unnamed.to_vec();
    args.push(("contact_profile", &named.profile.name));
    let envelope = try_run(&dir, &args).unwrap();
    let answer = result(&envelope);
    assert_eq!(
        string(answer, "scene/contact_profile/name"),
        named.profile.name
    );
    assert_eq!(
        string(answer, "scene/contact_profile/digest"),
        named.profile.digest()
    );
    let listed = |path: &str| -> Vec<String> {
        at(answer, path)
            .as_array()
            .expect("an array")
            .iter()
            .map(|t| t.as_str().expect("text").to_owned())
            .collect()
    };
    assert_eq!(
        listed("scene/contact_profile/failing_laws"),
        named.failing_laws
    );
    assert_eq!(listed("scene/contact_profile/defects"), named.defects);
    let recorded = listed("recorded_command");
    assert!(
        recorded
            .windows(2)
            .any(|w| w[0] == "--contact-profile" && w[1] == named.profile.name),
        "the recorded command runs the same profile again: {recorded:?}"
    );
    let plain = try_run(&dir, &unnamed).unwrap();
    let plain = result(&plain);
    assert_eq!(
        string(plain, "scene/contact_profile/name"),
        registry.default
    );
    assert_ne!(
        string(plain, "run"),
        string(answer, "run"),
        "the profile is part of the run's identity"
    );
}

#[test]
fn a_template_keeps_its_design_id_when_the_run_changes_contact_profile() {
    use frob_design::{Design, Family};

    let dir = scratch();
    let cart = Design::new(Family::Cart).unwrap();
    let id = cart.id().unwrap().to_string();
    fs::write(
        dir.join("cart.fbot"),
        cart.canonical_bytes().unwrap().as_bytes(),
    )
    .unwrap();
    let run = |name: &str| {
        let env = try_run(
            &dir,
            &[
                ("design", "cart.fbot"),
                ("seconds", "0.02"),
                ("contact_profile", name),
            ],
        )
        .unwrap();
        let answer = result(&env);
        assert_eq!(string(answer, "scene/design_document/design_id"), id);
        assert_eq!(string(answer, "scene/contact_profile/name"), name);
        let profile = &ContactProfiles::builtin().get(name).unwrap().profile;
        assert_eq!(
            string(answer, "scene/contact_profile/digest"),
            profile.digest()
        );
        string(answer, "run").to_owned()
    };
    assert_ne!(run("round-newton"), run("round-pgs-noslip-stiff"));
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
    assert_eq!(at(result(&mjcf), "scene/ground"), &Tree::Null);
    check_floor(result(&urdf), 0.8, 0.8, 0.8, "floor");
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
fn an_old_flat_episode_is_preserved_without_a_determinism_finding() {
    use super::super::stack_guard::{encode_episode_row, stack_identity_tree};
    use m0::TableId;

    let dir = scratch();
    let path = dir.join("ledger.db");
    fs::write(dir.join("slider.xml"), SLIDER).unwrap();
    let args = [
        ("design", "slider.xml"),
        ("scene", "flat"),
        ("hold", "home"),
        ("seconds", "0.1"),
    ];
    let SceneOrReplay::Checked(current) = prepare_at(&request(&args, None), &path, &dir).unwrap()
    else {
        panic!("unexpected replay in an empty directory")
    };
    // Recreate the pre-RC2-49 manifest independently, then actually solve the old mix.
    let default = ContactProfile::default_profile();
    let mut old = prepare(SLIDER, true, false, None, Some("home"), &default).unwrap();
    old.scene.add_ground_with_priority(-0.05, 0.8, 0).unwrap();
    let stack = stack_identity_tree(&BUILT_UNDER);
    let ground = object([("height_m", num(-0.05)), ("friction", num(0.8))]);
    let profile = old.scene.profile();
    let manifest = object([
        ("design", text(&current.name)),
        ("model_id", text(&current.model_id)),
        ("tier", text("referee")),
        ("h", Tree::Arr(vec![num(1), num(500)])),
        ("steps", num(50)),
        ("chunk_steps", num(m0::CHUNK_STEPS)),
        ("seed", text(0)),
        ("foundation_pin", text(&current.pin)),
        ("kernel", text("frob-fsim/referee:scene")),
        ("cone", text("elliptic")),
        (
            "contact_profile",
            object([
                ("name", text(&profile.name)),
                ("digest", text(profile.digest())),
            ]),
        ),
        ("ground", ground.clone()),
        ("start_digest", text(old.scene.state_digest())),
        ("control", Tree::Arr(vec![])),
        (
            "servo",
            object([("full_effort_at", num(0.3)), ("damping_time_s", num(0.03))]),
        ),
        ("stack", stack.clone()),
        ("stack_receipt", text(BUILT_UNDER.receipt)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    let digest = hash_blob(manifest.to_canonical().unwrap().as_bytes());
    let id = format!("r:{digest}");
    let row = object([
        ("run_id", text(&id)),
        ("manifest_hash", text(digest)),
        ("manifest", manifest),
        ("stack", stack),
        ("state", text("completed")),
    ])
    .to_canonical()
    .unwrap();
    for _ in 0..50 {
        old.control.step(&mut old.scene, current.h).unwrap();
    }
    let end = old.scene.state_digest();
    let chunk = object([
        ("index", num(0)),
        ("tick_range", Tree::Arr(vec![num(0), num(50)])),
        ("state_digest", text(&end)),
    ]);
    let episode = encode_episode_row(
        &id,
        &current.model_id,
        BUILT_UNDER,
        50,
        0,
        Tree::Arr(vec![num(1), num(10)]),
        Tree::Arr(vec![chunk]),
        &end,
        object([("ground", ground)]),
    )
    .unwrap();
    let key = m0::episode_key(&id);
    {
        let mut ledger = m0::open(&path).unwrap();
        let mut txn = ledger.begin().unwrap();
        txn.put(TableId::Run, id.as_bytes(), row.as_bytes())
            .unwrap();
        txn.put(TableId::Episode, key.as_bytes(), episode.as_bytes())
            .unwrap();
        txn.commit().unwrap();
    }
    let answer = try_run(&dir, &args).unwrap();
    assert_eq!(answer.exit().code(), 0);
    let new = result(&answer);
    assert_ne!(string(new, "run"), id);
    assert_ne!(string(new, "final_state_digest"), end);
    assert_eq!(at(new, "findings"), &Tree::Arr(vec![]));
    assert_eq!(at(new, "reproduced"), &Tree::Bool(false));
    let mut repeat = args;
    repeat[1] = ("scene", "flat:0.8");
    let again = try_run(&dir, &repeat).unwrap();
    assert_eq!(at(result(&again), "run"), at(new, "run"));
    assert_eq!(at(result(&again), "reproduced"), &Tree::Bool(true));
    let ledger = m0::open(&path).unwrap();
    for (table, key, expected) in [
        (TableId::Run, id.as_bytes(), row.as_bytes()),
        (TableId::Episode, key.as_bytes(), episode.as_bytes()),
    ] {
        assert_eq!(ledger.get_committed(table, key).unwrap().unwrap(), expected);
    }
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

#[test]
fn the_contact_profile_governs_duration_and_reports_a_replaced_file_step() {
    let dir = scratch();
    let file = SLIDER.replacen("timestep=\"0.002\"", "timestep=\"0.001\"", 1);
    assert_ne!(file, SLIDER);
    fs::write(dir.join("slider.xml"), file).unwrap();
    let run = |seconds: &str| {
        try_run(
            &dir,
            &[
                ("design", "slider.xml"),
                ("scene", "flat"),
                ("hold", "home"),
                ("seconds", seconds),
            ],
        )
    };
    let (code, pointer, observed, message) = refusal(run("0.001"));
    assert_eq!(code, "FROB-REF-802");
    assert_eq!(pointer, "/seconds");
    assert_eq!(observed, "0.001");
    assert!(message.contains("1/500"));
    assert!(!dir.join("ledger.db").exists());

    let answer = run("0.1").unwrap();
    let body = result(&answer);
    assert_eq!(at(body, "scene/step_s"), &Tree::Arr(vec![num(1), num(500)]));
    assert_eq!(at(body, "steps"), &num(50));
    assert_eq!(at(body, "sim_seconds"), &Tree::Arr(vec![num(1), num(10)]));
    let note = at(body, "import_loss")
        .as_array()
        .unwrap()
        .iter()
        .find(|note| string(note, "item") == "option.timestep")
        .expect("the profile replaced the requested timestep");
    assert_eq!(string(note, "kind"), "profile-override");
    let detail = string(note, "detail");
    assert!(detail.contains("0.001") && detail.contains("0.002"));
}

/// Whatever decides the motion decides the run's identity.
#[test]
fn a_changed_file_pose_or_length_is_another_run() {
    let dir = scratch();
    let shorter_step = QUADRUPED_XML.replacen("timestep=\"0.002\"", "timestep=\"0.001\"", 1);
    assert_ne!(shorter_step, QUADRUPED_XML);
    fs::write(dir.join("a.xml"), QUADRUPED_XML).unwrap();
    fs::write(dir.join("b.xml"), shorter_step).unwrap();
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

/// One robot and `others` bodies without a joint, in the shortest MJCF that says so.
fn crowd(others: usize) -> String {
    let robot = r#"<body name="r" pos="0 0 1"><freejoint/><geom size="1"/></body>"#;
    let other = r#"<body mocap="true"><geom size="1"/></body>"#.repeat(others);
    format!("<mujoco><worldbody>{robot}{other}</worldbody></mujoco>")
}

#[test]
fn a_robot_file_over_the_limit_is_refused_with_both_numbers_by_every_caller() {
    let dir = scratch();
    // The world and the robot count too, so 65,535 others are one body too many.
    let xml = crowd(65_535);
    fs::write(dir.join("crowd.xml"), &xml).unwrap();
    let names_the_limit = |fault: HandlerFault| {
        let HandlerFault::Refused { code, fields } = fault else {
            panic!("not a refusal")
        };
        assert_eq!((&*code, &*fields.pointer), ("FROB-REF-802", "/design"));
        assert_eq!(
            (&*fields.observed, &*fields.required, &*fields.unit),
            ("65537", "at most 65536", "bodies")
        );
    };
    let solo = [("design", "crowd.xml"), ("seconds", "1")];
    names_the_limit(try_run(&dir, &solo).err().unwrap());
    names_the_limit(design::open(&dir, "crowd.xml", "design").err().unwrap());
    // A run loads the opened file once more, in a batch with a draw.
    let source = Source::resolve(&xml, |_| Err("no includes".into())).unwrap();
    let (assets, options) = (Default::default(), SceneOptions::default());
    let draw = Randomization::default()
        .draw(WorldAddr::recorded(1, 1, 0))
        .unwrap();
    for loaded in [
        source.load(false, &assets, &options),
        source.load_draw(false, &assets, &options, draw),
    ] {
        names_the_limit(unloadable("design", &loaded.err().unwrap()));
    }
    // One body fewer loads.
    let source = Source::resolve(&crowd(65_534), |_| Err("no includes".into())).unwrap();
    assert!(source.load(false, &assets, &options).is_ok());
}

#[test]
fn a_robot_file_that_does_not_load_for_another_reason_is_told_in_its_own_words() {
    let kind = RefereeRefusalKind::Import { format: "mjcf" };
    let refusal = RefereeRefusal::new(kind, "missing mesh parts/corner.obj");
    let HandlerFault::Refused { fields, .. } = unloadable("design", &refusal) else {
        panic!("not a refusal")
    };
    assert_eq!(
        (&*fields.observed, &*fields.required, &*fields.unit),
        (
            "missing mesh parts/corner.obj",
            "a robot the referee can load",
            ""
        )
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

fn export(
    dir: &Path,
    run: &str,
    out: &str,
    options: &[(&str, &str)],
) -> Result<Envelope, HandlerFault> {
    let mut fields = vec![("run".to_owned(), text(run)), ("out".to_owned(), text(out))];
    fields.extend(options.iter().map(|(k, v)| (k.to_string(), text(v))));
    crate::handlers::telemetry::export_at(
        &DispatchCx::new(),
        &Tree::Obj(fields),
        &dir.join("ledger.db"),
        dir,
    )
}

fn slider_run(dir: &Path, ground: &str) -> String {
    fs::write(dir.join("slider.xml"), SLIDER).expect("write slider");
    let answer = try_run(
        dir,
        &[
            ("design", "slider.xml"),
            ("scene", ground),
            ("hold", "home"),
            ("seconds", "0.5"),
        ],
    )
    .expect("record slider");
    string(result(&answer), "run").to_owned()
}

#[test]
fn replay_does_not_create_or_initialize_a_store() {
    let dir = scratch();
    let ledger = dir.join("ledger.db");
    let run = format!("r:{}", hash_blob(b"missing"));
    assert_eq!(
        refusal(export(&dir, &run, "missing.html", &[])).2,
        "ledger unavailable"
    );
    assert!(!ledger.exists());
    fs::File::create_new(&ledger).expect("empty ledger");
    assert_eq!(
        refusal(export(&dir, &run, "empty.html", &[])).2,
        "ledger unavailable"
    );
    assert_eq!(ledger.metadata().expect("regular file").len(), 0);
    assert!(!dir.join("exports").exists());
}

#[test]
fn export_checks_only_the_rows_of_its_run_before_publication() {
    use frob_chronicle::replay::source_key;
    use m0::TableId;

    let dir = scratch();
    let path = dir.join("ledger.db");
    let run = slider_run(&dir, "flat:0.4");
    let output = crate::handlers::documents::Export::new(&dir, "checked.html").unwrap();
    let ledger = m0::open_existing(&path).unwrap();
    let trace = replay_for_export(&DispatchCx::new(), &ledger, &output, &run, "source", None)
        .expect("check original trace");
    let before = ledger.latest_commit_seq().unwrap();
    drop(ledger);

    let other = slider_run(&dir, "flat:0.8");
    assert_ne!(other, run);
    let mut ledger = m0::open_existing(&path).unwrap();
    assert_ne!(ledger.latest_commit_seq().unwrap(), before);
    trace.inputs.verify(&ledger).expect("unrelated commit");

    for (table, key) in [
        (TableId::Run, run.clone()),
        (TableId::Episode, m0::episode_key(&run)),
        (TableId::Meta, source_key(&run)),
    ] {
        let original = ledger
            .get_committed(table, key.as_bytes())
            .unwrap()
            .unwrap();
        let mut changed = original.clone();
        changed.push(b' ');
        let mut txn = ledger.begin().unwrap();
        txn.put(table, key.as_bytes(), &changed).unwrap();
        txn.commit().unwrap();
        let err = trace.inputs.verify(&ledger).expect_err("row changed");
        assert!(matches!(err, HandlerFault::Refused { code, fields }
            if code == "FROB-REF-802" && fields.observed == "run changed during export"));
        let mut txn = ledger.begin().unwrap();
        txn.put(table, key.as_bytes(), &original).unwrap();
        txn.commit().unwrap();
        trace.inputs.verify(&ledger).expect("same bytes again");
    }
    assert!(!dir.join("exports").exists());
}

#[test]
fn retained_robot_and_home_replay_without_a_file_or_ledger_writes() {
    let dir = scratch();
    let run = slider_run(&dir, "flat");
    // Replacing the original input must neither change the export nor be read implicitly.
    fs::write(dir.join("slider.xml"), "different robot").expect("change the file");
    let sequence = || {
        m0::open_existing(&dir.join("ledger.db"))
            .expect("open")
            .latest_commit_seq()
            .expect("sequence")
    };
    let before = sequence();
    let a = export(&dir, &run, "a.html", &[]).expect("export retained scene");
    let b = export(&dir, &run, "nested/b.html", &[]).expect("second export");
    assert_eq!(before, sequence());
    assert_eq!(at(result(&a), "blake3"), at(result(&b), "blake3"));
    let bytes = fs::read(dir.join("exports/a.html")).expect("page");
    assert_eq!(
        bytes,
        fs::read(dir.join("exports/nested/b.html")).expect("identical page")
    );
    assert_eq!(string(result(&a), "blake3"), hash_blob(&bytes).to_hex());
    assert_eq!(number(result(&a), "bytes") as usize, bytes.len());
    assert_eq!(
        number(result(&a), "sizes/page_bytes") + number(result(&a), "sizes/data_bytes"),
        bytes.len() as f64
    );
    let entry = lookup("telemetry.export-html").expect("row");
    let raw = lookup_schema(entry.output_schema.as_str()).expect("output schema");
    Schema::compile_json(raw)
        .expect("schema")
        .validate(result(&a))
        .expect("result");
    let body = a.to_canonical().expect("wire");
    crate::envelope::read_envelope(body.as_bytes()).expect("valid envelope");
    let wire = Tree::parse(body.as_bytes()).expect("JSON");
    for key in [
        "execution_authorized",
        "hardware_safety_signoff",
        "sim_to_real_certified",
    ] {
        assert_eq!(
            at(&wire, &format!("authorization/{key}")),
            &Tree::Bool(false)
        );
    }
    assert_eq!(string(&wire, "evidence/class"), "Estimated");
    let wrong = refusal(export(
        &dir,
        &run,
        "wrong.html",
        &[("source", "slider.xml")],
    ));
    assert_eq!(wrong.1, "/source");
    assert!(!dir.join("exports/wrong.html").exists());
    let duplicate = refusal(export(&dir, &run, "a.html", &[]));
    assert_eq!(duplicate.2, "existing destination");
    assert_eq!(
        bytes,
        fs::read(dir.join("exports/a.html")).expect("untouched")
    );
}

#[test]
fn legacy_scene_requires_matching_original_bytes_and_reconstructed_start() {
    let dir = scratch();
    let run = slider_run(&dir, "flat");
    let original = m0::open_existing(&dir.join("ledger.db")).expect("original");
    // An old ledger has only the manifest and episode, including a home keyframe's
    // initial velocity. It cannot be recreated from control values alone.
    let old = scratch();
    let mut ledger = m0::open(&old.join("ledger.db")).expect("legacy");
    let mut txn = ledger.begin().expect("transaction");
    for (table, key) in [
        (m0::TableId::Run, run.clone()),
        (m0::TableId::Episode, m0::episode_key(&run)),
    ] {
        let bytes = original
            .get_committed(table, key.as_bytes())
            .expect("read")
            .expect("row");
        txn.put(table, key.as_bytes(), &bytes)
            .expect("copy old row");
    }
    txn.commit().expect("commit");
    drop(ledger);
    let missing = refusal(export(&old, &run, "missing.html", &[]));
    assert_eq!(missing.1, "/source");
    assert!(missing.2.contains("file:") && missing.2.contains(&run));
    fs::write(old.join("source.xml"), QUADRUPED_XML).expect("wrong file");
    let with_source = [("source", "source.xml")];
    assert_eq!(
        refusal(export(&old, &run, "wrong.html", &with_source)).1,
        "/source"
    );
    assert!(!old.join("exports").exists());
    fs::write(old.join("source.xml"), SLIDER).expect("right file");
    let new = export(&dir, &run, "new.html", &[]).expect("retained source");
    let legacy = export(&old, &run, "old.html", &with_source).expect("restored source");
    assert_eq!(at(result(&legacy), "blake3"), at(result(&new), "blake3"));

    let output = crate::handlers::documents::Export::new(&old, "late.html").unwrap();
    let mut ledger = m0::open_existing(&old.join("ledger.db")).unwrap();
    let trace = replay_for_export(
        &DispatchCx::new(),
        &ledger,
        &output,
        &run,
        "source",
        Some("source.xml"),
    )
    .expect("reconstruct legacy source");
    trace.inputs.verify(&ledger).expect("still absent");
    let key = frob_chronicle::replay::source_key(&run);
    let bytes = original
        .get_committed(m0::TableId::Meta, key.as_bytes())
        .unwrap()
        .unwrap();
    let mut txn = ledger.begin().unwrap();
    txn.put(m0::TableId::Meta, key.as_bytes(), &bytes).unwrap();
    txn.commit().unwrap();
    assert!(
        matches!(trace.inputs.verify(&ledger), Err(HandlerFault::Refused { code, .. })
        if code == "FROB-REF-802")
    );
    assert!(!old.join("exports/late.html").exists());
}

#[test]
fn pre_document_run_replays_with_the_byte_and_format_model_id() {
    use super::super::stack_guard::encode_episode_row;
    use m0::TableId;
    let dir = scratch();
    let name = format!("file:{}", hash_blob(SLIDER.as_bytes()));
    // Recreate the original model term directly without the RC2-10 loader.
    let raw = object([
        ("file", text(hash_blob(SLIDER.as_bytes()))),
        ("format", text("mjcf")),
    ])
    .to_canonical()
    .unwrap();
    let model_id = format!("m:{}", hash_blob(raw.as_bytes()));
    let pin = foundation_pin().unwrap();
    let default = ContactProfile::default_profile();
    let mut initial = prepare(SLIDER, true, false, Some(0.8), Some("home"), &default).unwrap();
    let facts = initial.scene.facts().clone();
    let (n, d, h) = step_length(facts.step_s).unwrap();
    let start = initial.scene.state_digest();
    let controls: Vec<_> = facts
        .controls
        .iter()
        .cloned()
        .zip(initial.control.iter().copied())
        .collect();
    let profile = initial.scene.profile();
    let digest = profile.digest();
    let manifest = SceneManifest {
        design: &name,
        model_id: &model_id,
        foundation_pin: &pin,
        step: (n, d),
        steps: 50,
        seed: 0,
        cone: facts.cone.as_str(),
        contact_profile: (&profile.name, &digest),
        ground: initial.ground,
        world: None,
        start_digest: &start,
        control: &controls,
        controller: None,
        servo: initial
            .servos
            .then_some((SERVO_FULL_EFFORT_AT, SERVO_DAMPING_TIME_S)),
        motors: None,
        stack: BUILT_UNDER,
    };
    let run = format!("r:{}", manifest.digest().unwrap());
    let row = manifest.run_row(&run, "completed").unwrap();
    for _ in 0..50 {
        initial.scene.step(&initial.control, h).unwrap();
    }
    let end = initial.scene.state_digest();
    let chunks = Tree::Arr(vec![object([
        ("index", num(0)),
        ("tick_range", Tree::Arr(vec![num(0), num(50)])),
        ("state_digest", text(&end)),
    ])]);
    let (sn, sd) = reduced(50 * n as u128, d as u128).unwrap();
    let episode = encode_episode_row(
        &run,
        &model_id,
        BUILT_UNDER,
        50,
        0,
        Tree::Arr(vec![num(sn), num(sd)]),
        chunks,
        &end,
        Tree::Null,
    )
    .unwrap();
    let mut ledger = m0::open(&dir.join("ledger.db")).unwrap();
    let mut txn = ledger.begin().unwrap();
    txn.put(TableId::Run, run.as_bytes(), row.as_bytes())
        .unwrap();
    txn.put(
        TableId::Episode,
        m0::episode_key(&run).as_bytes(),
        episode.as_bytes(),
    )
    .unwrap();
    txn.commit().unwrap();
    drop(ledger);
    fs::write(dir.join("saved.xml"), SLIDER).unwrap();
    let replay = export(&dir, &run, "old.html", &[("source", "saved.xml")]).expect("pre-RC2-10");
    let header = &at(result(&replay), "runs").as_array().unwrap()[0];
    assert_eq!(string(header, "model_id"), model_id);
    assert_eq!(string(header, "final_state_digest"), end);
    fs::write(dir.join("another.xml"), format!("{SLIDER}\n")).unwrap();
    let wrong = refusal(export(
        &dir,
        &run,
        "other.html",
        &[("source", "another.xml")],
    ));
    assert_eq!(wrong.1, "/source");
    assert!(!dir.join("exports/other.html").exists());
}

/// Writes `robot.fbot` and drives it with the baseline controller (RC2-14).
fn drive(
    dir: &Path,
    family: frob_design::Family,
    edits: &[(&str, &str)],
    more: &[(&str, &str)],
) -> Result<Envelope, HandlerFault> {
    let design = frob_design::Design::new(family).expect("template");
    let design = design.edited(edits).expect("edits").0;
    let bytes = design.canonical_bytes().expect("canonical document");
    fs::write(dir.join("robot.fbot"), bytes.as_bytes()).expect("design file");
    let mut args = vec![("design", "robot.fbot"), ("controller", "auto")];
    args.extend(more);
    try_run(dir, &args)
}

const FOUR_DRIVEN: [(&str, &str); 2] = [("rear_left", "driven"), ("rear_right", "driven")];

#[test]
fn a_robot_drives_by_itself_and_its_replay_and_export_repeat_the_drive() {
    let dir = scratch();
    let go = |seconds| {
        let more = [("seconds", seconds)];
        drive(&dir, frob_design::Family::Cart, &FOUR_DRIVEN, &more).expect("a cart that steers")
    };
    let answer = go("1.5");
    let driven = result(&answer);
    let entry = lookup("sim.run").unwrap();
    let schema = lookup_schema(entry.output_schema.as_str()).unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    schema.validate(driven).unwrap();
    assert_eq!(string(driven, "scene/controller/class"), "wheeled");
    assert_eq!(string(driven, "scene/controller/timing/from"), "design");
    assert_eq!(at(driven, "scene/drive/fell"), &Tree::Bool(false));
    assert_eq!(number(driven, "scene/ground/friction"), FLOOR_FRICTION);
    let speed = number(driven, "scene/controller/speed_m_s");
    let gone = number(driven, "scene/drive/gone_m");
    assert!(
        speed > 0. && gone > 0.1 && gone < speed,
        "{gone} m at {speed} m/s"
    );
    assert!(number(driven, "scene/drive/most_error_m") < 0.02);

    // The same drive again, and one that is longer.
    let run = string(driven, "run");
    let again = go("1.5");
    assert_eq!(string(result(&again), "run"), run);
    let digest = |answer: &Envelope| at(result(answer), "final_state_digest").clone();
    assert_eq!(digest(&again), digest(&answer));
    let longer = go("1.6");
    assert_ne!(string(result(&longer), "run"), run);
    assert_ne!(digest(&longer), digest(&answer));

    let replay = replay_retained_scene(&dir, run, "replay-drive");
    assert_eq!(string(&replay, "result/result"), "Bitwise");
    assert_eq!(at(&replay, "result/to"), at(driven, "steps"));
    export(&dir, run, "drive.html", &[]).expect("the drive as a page");
    assert!(dir.join("exports/drive.html").exists());
}

/// The payload is 20 mm ahead of the axle, which tips the robot over unless a controller leans it back.
#[test]
fn a_balancer_stays_up_under_its_controller_and_falls_without_it() {
    let dir = scratch();
    let more = [("seconds", "1.5")];
    let ahead = [("rated_payload", "1kg"), ("payload_x", "20mm")];
    let answer = drive(&dir, frob_design::Family::Balancer, &ahead, &more).expect("a balancer");
    let driven = result(&answer);
    assert_eq!(string(driven, "scene/controller/class"), "balancing");
    assert_eq!(at(driven, "scene/drive/fell"), &Tree::Bool(false));
    assert!(number(driven, "scene/drive/worst_tilt_rad") < 0.2);
    let alone = [("design", "robot.fbot"), ("seconds", "1.5")];
    let alone = try_run(&dir, &alone).expect("the same robot by itself");
    let alone = result(&alone);
    assert!(alone.get("scene").unwrap().get("controller").is_none());
    // The first link turns about the axle, so its height says nothing.
    let tilt = |answer| number(answer, "scene/base/tilt_change_deg");
    assert!(
        tilt(alone) > 30. && tilt(driven) < 12.,
        "{} degrees without a controller, {} with one",
        tilt(alone),
        tilt(driven)
    );
}

#[test]
fn a_drive_without_a_controller_is_refused_before_the_ledger_opens() {
    let dir = scratch();
    // Two driven wheels against two fixed ones do not steer.
    let fixed = refusal(drive(&dir, frob_design::Family::Cart, &[], &[]));
    assert_eq!(
        (fixed.0.as_str(), fixed.1.as_str()),
        ("FROB-REF-421", "/controller")
    );
    let hold = [("hold", "home")];
    let hold = refusal(drive(&dir, frob_design::Family::Cart, &FOUR_DRIVEN, &hold));
    assert_eq!(
        (hold.0.as_str(), hold.1.as_str()),
        ("FROB-REF-802", "/hold")
    );
    assert!(!dir.join("ledger.db").exists());
}

/// Writes a generated world for `--scene`.
fn save_world(dir: &Path, name: &str, family: &str, set: &[(&str, &str)]) {
    use frob_scene::terrain::{Family, World};
    let family = Family::parse(family, "family").expect("family");
    let world = World::new(family, 3, set, &[]).expect("world");
    let bytes = world.canonical_bytes().expect("recipe");
    fs::write(dir.join(name), bytes.as_bytes()).expect("world file");
}

/// A level world stops a sliding box where `--scene flat` stops it, and even where the robot states a priority.
#[test]
fn a_world_decides_the_friction_and_says_when_its_priority_rose() {
    let dir = scratch();
    fs::write(dir.join("slider.xml"), SLIDER).unwrap();
    let rubber = SLIDER.replace(
        "<geom ",
        r#"<geom priority="2" friction="0.9 0.005 0.0001" "#,
    );
    fs::write(dir.join("rubber.xml"), rubber).unwrap();
    save_world(&dir, "level.fscene", "flat", &[("friction", "0.4")]);
    let expected = 2. * 2. / (2. * 0.4 * 9.81);
    for (design, scene, priority) in [
        ("slider.xml", "flat:0.4", None),
        ("slider.xml", "level.fscene", Some(1.)),
        ("rubber.xml", "level.fscene", Some(3.)),
    ] {
        let args = [
            ("design", design),
            ("scene", scene),
            ("hold", "home"),
            ("seconds", "1.5"),
        ];
        let answer = try_run(&dir, &args).expect("a run");
        let result = result(&answer);
        let entry = lookup("sim.run").unwrap();
        let schema = lookup_schema(entry.output_schema.as_str()).unwrap();
        let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
        schema.validate(result).unwrap();
        let way = number(result, "scene/base/displacement_xy_m");
        assert!(
            (way / expected - 1.).abs() < 0.02,
            "{design} on {scene}: {way} m, expected {expected} m"
        );
        check_floor(result, 0.4, 0.4, 0.4, "floor");
        let world = at(result, "scene").get("world");
        assert_eq!(world.map(|w| number(w, "priority")), priority);
        if let Some(world) = world {
            assert_eq!(string(world, "family"), "flat");
            let origin = at(world, "origin_m").as_array().unwrap();
            let origin: Vec<_> = origin.iter().map(|v| v.as_f64().unwrap()).collect();
            assert_eq!(origin, [0., 0., -0.05]);
        }
        let notes = at(result, "import_loss").as_array().unwrap();
        let raised = notes
            .iter()
            .find(|n| string(n, "kind") == "priority-raised");
        assert_eq!(raised.is_some(), priority == Some(3.));
        if let Some(note) = raised {
            let detail = string(note, "detail");
            assert!(
                detail.contains("priority 2") && detail.contains("3 instead of 1"),
                "{detail}"
            );
        }
    }
}

/// The recipe is part of the run, so its replay and its page need no world file.
#[test]
fn a_robot_drives_in_a_world_and_the_replay_makes_the_world_again() {
    let dir = scratch();
    let lip = |height| {
        let set = [("height", height), ("approach", "400mm"), ("length", "1m")];
        save_world(&dir, "lip.fscene", "lip", &set);
    };
    lip("5mm");
    let more = [("seconds", "3"), ("scene", "lip.fscene")];
    let go = || drive(&dir, frob_design::Family::Cart, &FOUR_DRIVEN, &more).expect("a drive");
    let answer = go();
    let driven = result(&answer);
    assert_eq!(string(driven, "scene/controller/course"), "goal");
    assert_eq!(string(driven, "scene/controller/terrain"), "unknown");
    assert_eq!(string(driven, "scene/world/family"), "lip");
    on_the_lip(driven);
    let run = string(driven, "run");
    assert_eq!(string(result(&go()), "run"), run);

    lip("6mm");
    let other = go();
    let other = result(&other);
    assert_ne!(string(other, "run"), run);
    let world = "scene/world/scene_id";
    assert_ne!(string(other, world), string(driven, world));

    let replay = replay_retained_scene(&dir, run, "replay-in-a-world");
    assert_eq!(string(&replay, "result/result"), "Bitwise");
    assert_eq!(at(&replay, "result/to"), at(driven, "steps"));
    export(&dir, run, "lip.html", &[]).expect("the drive as a page");
    assert!(dir.join("exports/lip.html").exists());
}

/// Both carts of the sill task climb a generated lip from rest to within 3 mm of the static limit that
/// `crates/frob-fsim/tests/threshold_cart.rs` states for them with 6 kg, under the default contact profile, and as fast as the
/// sill of that test. No run can start there: a robot stands wholly before the lip, and the way to it adds height.
#[test]
fn the_sill_carts_climb_a_generated_lip_to_their_static_limit() {
    use frob_fsim::referee::sill::{Cart, SillWorld};
    let dir = scratch();
    // The first step after which the front axle is on top, within 2 s.
    let climbs = |cart: &Cart, friction: f64, height_mm: f64, generated: bool| {
        let sill = SillWorld {
            lip_m: height_mm / 1e3,
            edge_m: 0.002,
            mu: friction,
            payload_kg: 6.,
            payload_x_m: 0.,
            gap_m: 0.0002,
        };
        let file = cart.compose(&sill).expect("a loaded cart");
        let source = Source::resolve(&file, |_| Ok(None)).expect("one file");
        // As in every run with a world, the ground in the file is left out.
        let mut scene = source
            .load(generated, &Default::default(), &SceneOptions::default())
            .expect("a scene");
        if generated {
            let (height, friction) = (format!("{height_mm:.2}mm"), friction.to_string());
            let set = [("height", height.as_str()), ("friction", &friction)];
            save_world(&dir, "lip.fscene", "lip", &set);
            let lip = Terrain::read(&dir, "lip.fscene").expect("a lip");
            let start = [cart.sill_x_m(&sill) - lip.world.approach_m(), 0., 0.];
            scene
                .add_fixed(&lip.bodies(start, 1.), scene.ground_priority())
                .expect("the lip");
        }
        let control = vec![cart.target_rate_rad_s(); scene.facts().controls.len()];
        let top = cart.front_radius_m + 0.75 * sill.lip_m;
        let step = scene.profile().step;
        (0..1000_u32).find(|_| {
            scene.step(&control, step).expect("a step");
            scene.link_motion("front_left").expect("a wheel").position_m[2] > top
        })
    };
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/flagship");
    for (name, limits) in [
        ("cart-60", [(0.4, 4.43), (0.7, 11.21), (1., 18.16)]),
        ("cart-75", [(0.4, 5.51), (0.7, 13.92), (1., 16.97)]),
    ] {
        let xml = fs::read_to_string(fixtures.join(format!("{name}.xml"))).expect("a cart");
        let cart = Cart::from_mjcf(&xml).expect("a cart");
        for (friction, limit_mm) in limits {
            // A lip is higher than the 2 mm radius of its edge.
            let low = f64::max(limit_mm - 3., 2.25);
            let [here, there] = [true, false].map(|g| climbs(&cart, friction, low, g));
            let same = here.zip(there).is_some_and(|(a, b)| a.abs_diff(b) <= 2);
            assert!(
                same,
                "{name}, {friction}: {low} mm in {here:?} steps, not {there:?}"
            );
            let high = limit_mm + 3.;
            let up = climbs(&cart, friction, high, true);
            assert_eq!(up, None, "{name}, {friction}: {high} mm");
        }
    }
}

/// The robot stands on the lip of 5 mm, but for the 0.3 mm that its wheels sink in.
fn on_the_lip(driven: &Tree) {
    let rise = number(driven, "scene/base/rise_m");
    assert!((rise - 0.005).abs() < 0.0005, "it rose by {rise} m");
}

/// The way through a world leads along its x axis. A cart that looks along y turns before it sets off, and does not pass
/// the lip by.
#[test]
fn a_robot_that_looks_aside_meets_the_lip_all_the_same() {
    let dir = scratch();
    let wheel = |name: &str, x: f64, y: f64| {
        format!(
            r#"<body name="{name}" pos="{x} {y} 0"><joint name="{name}" axis="0 1 0"/>
            <geom type="cylinder" size="0.06 0.02" quat="0.70710678 0.70710678 0 0" mass="0.5"/></body>"#
        )
    };
    let names = ["fl", "fr", "rl", "rr"];
    let places = [(0.15, 0.15), (0.15, -0.15), (-0.15, 0.15), (-0.15, -0.15)];
    let wheels = names.iter().zip(places).map(|(n, (x, y))| wheel(n, x, y));
    let drives = names
        .map(|n| format!(r#"<velocity joint="{n}" kv="2" ctrlrange="-20 20" forcerange="-3 3"/>"#));
    let xml = format!(
        r#"<mujoco><option timestep="0.002"/><worldbody>
        <body name="cart" pos="0 0 0.06" euler="0 0 90"><freejoint/>
        <geom type="box" size="0.18 0.1 0.03" mass="4"/>{}</body></worldbody>
        <actuator>{}</actuator></mujoco>"#,
        wheels.collect::<String>(),
        drives.concat()
    );
    fs::write(dir.join("aside.xml"), xml).unwrap();
    let set = [("height", "5mm"), ("approach", "400mm"), ("length", "2m")];
    save_world(&dir, "lip.fscene", "lip", &set);
    let args = [
        ("design", "aside.xml"),
        ("controller", "auto"),
        ("seconds", "8"),
        ("scene", "lip.fscene"),
    ];
    let answer = try_run(&dir, &args).expect("a drive");
    let driven = result(&answer);
    assert_eq!(string(driven, "scene/controller/course"), "goal");
    on_the_lip(driven);
}

#[test]
fn a_world_that_does_not_fit_is_refused_before_the_ledger_opens() {
    let dir = scratch();
    let long = r#"<mujoco><worldbody><body name="beam"><freejoint/>
      <geom type="box" size="1.2 0.1 0.05" mass="2"/></body></worldbody></mujoco>"#;
    for (name, xml) in [
        ("slider.xml", SLIDER.to_owned()),
        ("long.xml", long.to_owned()),
    ] {
        fs::write(dir.join(name), xml).unwrap();
    }
    save_world(&dir, "lip.fscene", "lip", &[("height", "20mm")]);
    save_world(&dir, "sharp.fscene", "lip", &[("edge_radius", "1mm")]);
    let recipe = fs::read_to_string(dir.join("lip.fscene")).unwrap();
    let edited = recipe.replacen("20mm", "21mm", 1);
    assert_ne!(edited, recipe);
    fs::write(dir.join("edited.fscene"), edited).unwrap();
    for (design, scene, part) in [
        ("slider.xml", "missing.fscene", ""),
        ("slider.xml", "edited.fscene", "shapes_digest"),
        ("slider.xml", "sharp.fscene", "0.001"),
        ("long.xml", "lip.fscene", "1.2"),
        ("quadruped-12", "lip.fscene", "own surroundings"),
    ] {
        let args = [("design", design), ("scene", scene), ("seconds", "0.1")];
        let (code, pointer, observed, _) = refusal(try_run(&dir, &args));
        let refused = (code.as_str(), pointer.as_str());
        assert_eq!(refused, ("FROB-REF-802", "/scene"), "{design} {scene}");
        assert!(observed.contains(part), "{design} {scene}: {observed}");
    }
    assert!(!dir.join("ledger.db").exists());
}

fn replay_retained_scene(dir: &Path, run: &str, key: &str) -> Tree {
    use crate::dispatch::{Dispatch, InProcess};
    use crate::handlers::handler_table;

    let entry = lookup("sim.replay").unwrap();
    let registry = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &merged, registry).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [(entry.name.to_owned(), schema)].into(),
        registry.clone(),
    );
    let runner = InProcess::new(pipeline, handler_table()).with_store_path(dir.join("ledger.db"));
    let req = Request::new(entry.name, object([("run", text(run)), ("world", num(0))]))
        .with_common(CommonArgs {
            idempotency_key: Some(key.to_owned()),
            ..Default::default()
        });
    let (_, env) = runner
        .submit(&DispatchCx::new(), &req)
        .unwrap()
        .into_parts()
        .unwrap();
    env.tree().clone()
}

#[test]
fn replay_uses_the_recorded_template_and_default_ground_after_an_edit() {
    use frob_design::{Design, Family};
    let dir = scratch();
    let cart = Design::new(Family::Cart).expect("cart template");
    let bytes = cart.canonical_bytes().expect("canonical document");
    let digest = hash_blob(bytes.as_bytes()).to_hex();
    fs::write(dir.join("cart.fbot"), bytes.as_bytes()).expect("initial cart");
    let answer =
        try_run(&dir, &[("design", "cart.fbot"), ("seconds", "0.1")]).expect("implicit flat floor");
    let original = result(&answer);
    assert_eq!(number(original, "scene/ground/friction"), FLOOR_FRICTION);
    assert_eq!(
        string(original, "scene/design_document/design_id"),
        cart.id().unwrap().to_string()
    );
    let run = string(original, "run");
    let a = export(&dir, run, "before.html", &[("source", "cart.fbot")]).expect("supplied");
    let updated = cart.edited(&[("wheel_radius", "75mm")]).expect("edit").0;
    fs::write(
        dir.join("cart.fbot"),
        updated.canonical_bytes().unwrap().as_bytes(),
    )
    .expect("edit");
    let b = export(&dir, run, "after.html", &[]).expect("retained");
    assert_eq!(at(result(&a), "blake3"), at(result(&b), "blake3"));
    assert_eq!(
        refusal(export(&dir, run, "other.html", &[("source", "cart.fbot")])).1,
        "/source"
    );
    assert!(!dir.join("exports/other.html").exists());

    let replay = replay_retained_scene(&dir, run, "replay-after-edit");
    assert_eq!(string(&replay, "result/result"), "Bitwise");
    assert_eq!(at(&replay, "result/to"), at(original, "steps"));

    let mut ledger = m0::open_existing(&dir.join("ledger.db")).expect("ledger");
    let mut txn = ledger.begin().expect("begin");
    let key = frob_chronicle::replay::blob_key(&digest);
    let mut stored = txn
        .get(m0::TableId::Meta, key.as_bytes())
        .unwrap()
        .expect("retained cart");
    assert_eq!(stored, bytes.as_bytes());
    stored[0] ^= 1;
    txn.put(m0::TableId::Meta, key.as_bytes(), &stored)
        .expect("corrupt document");
    txn.commit().expect("commit");
    drop(ledger);
    let bad = refusal(export(&dir, run, "corrupt.html", &[]));
    assert_eq!(bad.0, "FROB-REF-802");
    assert_eq!(bad.2, "damaged or oversized robot blob");
    assert!(!dir.join("exports/corrupt.html").exists());
    let replay = replay_retained_scene(&dir, run, "replay-after-corruption");
    assert_eq!(string(&replay, "refusal/code"), bad.0);
    assert_eq!(string(&replay, "refusal/observed"), bad.2);
}

#[test]
fn replay_binds_the_design_even_if_the_imported_xml_is_identical() {
    let dir = scratch();
    fs::write(dir.join("quad.mjcf"), QUADRUPED_XML).expect("floor and robot");
    let initial = design::open(&dir, "quad.mjcf", "design").unwrap().design;
    let edited = initial.edited(&[("control_period", "15ms")]).unwrap().0;
    assert_eq!(initial.source(), edited.source());
    assert_ne!(initial.id().unwrap(), edited.id().unwrap());
    for (name, doc) in [("initial.fbot", initial), ("edited.fbot", edited)] {
        fs::write(dir.join(name), doc.canonical_bytes().unwrap().as_bytes()).expect("save design");
    }
    // The selected world strips the original floor on both runs. The document
    // retains it, so replay must repeat precisely the same substitution.
    let solve = |name| {
        try_run(
            &dir,
            &[
                ("design", name),
                ("scene", "flat:0.65"),
                ("hold", "home"),
                ("seconds", "0.1"),
            ],
        )
        .expect("replaced world")
    };
    let a = solve("initial.fbot");
    let b = solve("edited.fbot");
    let run = string(result(&a), "run");
    assert_ne!(run, string(result(&b), "run"));
    assert_eq!(
        string(result(&a), "scene/design"),
        string(result(&b), "scene/design")
    );
    assert_eq!(
        string(result(&a), "final_state_digest"),
        string(result(&b), "final_state_digest")
    );
    let saved = export(&dir, run, "recorded.html", &[]).expect("document and substituted world");
    let xml = export(&dir, run, "xml.html", &[("source", "quad.mjcf")]).expect("same design");
    assert_eq!(at(result(&saved), "blake3"), at(result(&xml), "blake3"));
    let bad = refusal(export(
        &dir,
        run,
        "wrong.html",
        &[("source", "edited.fbot")],
    ));
    assert_eq!(
        (bad.0.as_str(), bad.1.as_str()),
        ("FROB-REF-802", "/source")
    );
    assert!(!dir.join("exports/wrong.html").exists());
    let wrong_comparison = refusal(export(
        &dir,
        run,
        "compare.html",
        &[
            ("compare", string(result(&b), "run")),
            ("compare_source", "initial.fbot"),
        ],
    ));
    assert_eq!(wrong_comparison.1, "/compare_source");
    assert!(!dir.join("exports/compare.html").exists());
}

#[test]
fn retained_mesh_has_no_fallback_to_an_ambient_file() {
    use frob_chronicle::replay::blob_key;
    use m0::TableId;

    let dir = scratch();
    let xml = r#"<mujoco><asset><mesh name="tetra" file="sole.obj"/></asset>
        <worldbody><body name="foot"><freejoint/>
        <inertial pos="0 0 0" mass="1" diaginertia="0.01 0.01 0.01"/>
        <geom type="mesh" mesh="tetra"/></body></worldbody></mujoco>"#;
    let mesh = b"v 0 0 0\nv 0.1 0 0\nv 0 0.1 0\nv 0 0 0.1\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n";
    fs::write(dir.join("mesh.xml"), xml).unwrap();
    fs::write(dir.join("sole.obj"), mesh).unwrap();
    let document = design::open(&dir, "mesh.xml", "design")
        .expect("original model")
        .design
        .canonical_bytes()
        .unwrap();
    let answer = try_run(&dir, &[("design", "mesh.xml"), ("seconds", "0.1")]).expect("mesh run");
    let run = string(result(&answer), "run");
    fs::write(dir.join("sole.obj"), "unrelated bytes").unwrap();
    let saved = export(&dir, run, "stored.html", &[]).expect("from the retained asset only");
    assert!(number(result(&saved), "bytes") > 0.);
    // A portable document can provide its own blob. A symlink in that
    // location must not fall through to even a matching project mesh.
    let digest = hash_blob(mesh).to_hex();
    let portable = dir.join("portable");
    fs::create_dir_all(portable.join("blobs")).unwrap();
    fs::write(portable.join("foot.fbot"), document.as_bytes()).unwrap();
    fs::write(portable.join("blobs").join(&digest), mesh).unwrap();
    let supplied = export(
        &dir,
        run,
        "supplied.html",
        &[("source", "portable/foot.fbot")],
    )
    .expect("portable project blob");
    assert_eq!(
        at(result(&saved), "blake3"),
        at(result(&supplied), "blake3")
    );
    let linked = dir.join("linked");
    fs::create_dir_all(linked.join("blobs")).unwrap();
    fs::write(linked.join("foot.fbot"), document.as_bytes()).unwrap();
    fs::write(linked.join("sole.obj"), mesh).unwrap();
    std::os::unix::fs::symlink("../sole.obj", linked.join("blobs").join(digest)).unwrap();
    let refused = refusal(export(
        &dir,
        run,
        "linked.html",
        &[("source", "linked/foot.fbot")],
    ));
    assert_eq!(refused.0, "FROB-REF-734");
    assert_eq!(refused.1, "/source");
    assert!(!dir.join("exports/linked.html").exists());
    assert!(export(&dir, run, "invalid.html", &[("source", "mesh.xml")]).is_err());
    assert!(!dir.join("exports/invalid.html").exists());
    fs::write(dir.join("sole.obj"), mesh).unwrap();
    let original = m0::open_existing(&dir.join("ledger.db")).expect("source ledger");
    let partial = scratch();
    fs::write(partial.join("sole.obj"), mesh).unwrap();
    let source_key = frob_chronicle::replay::source_key(run);
    let metadata = original
        .get_committed(TableId::Meta, source_key.as_bytes())
        .unwrap()
        .unwrap();
    let source = Tree::parse(&metadata).unwrap();
    let key = blob_key(string(&source, "document"));
    let mut ledger = m0::open(&partial.join("ledger.db")).unwrap();
    let mut txn = ledger.begin().unwrap();
    for (table, name) in [
        (TableId::Run, run.to_owned()),
        (TableId::Episode, m0::episode_key(run)),
        (TableId::Meta, source_key),
        (TableId::Meta, key),
    ] {
        let row = original
            .get_committed(table, name.as_bytes())
            .unwrap()
            .unwrap();
        txn.put(table, name.as_bytes(), &row).unwrap();
    }
    txn.commit().unwrap();
    drop(ledger);
    let missing = refusal(export(&partial, run, "missing.html", &[]));
    assert_eq!(missing.2, "missing robot blob");
    assert!(!partial.join("exports").exists());
    let mesh_key = blob_key(&hash_blob(mesh).to_hex());
    let mut ledger = m0::open_existing(&partial.join("ledger.db")).unwrap();
    let mut txn = ledger.begin().unwrap();
    txn.put(TableId::Meta, mesh_key.as_bytes(), b"wrong bytes")
        .unwrap();
    txn.commit().unwrap();
    drop(ledger);
    let wrong = refusal(export(&partial, run, "wrong.html", &[]));
    assert_eq!(wrong.2, "damaged or oversized robot blob");
    assert!(!partial.join("exports").exists());
}

#[test]
fn one_edited_trace_byte_refuses_before_publishing() {
    let dir = scratch();
    let run = slider_run(&dir, "flat");
    let mut ledger = m0::open_existing(&dir.join("ledger.db")).expect("open");
    let key = m0::episode_key(&run);
    let mut txn = ledger.begin().expect("transaction");
    let mut data = txn
        .get(m0::TableId::Episode, key.as_bytes())
        .expect("read")
        .expect("record");
    let tag = b"\"state_digest\":\"";
    let at = data
        .windows(tag.len())
        .position(|w| w == tag)
        .expect("first chunk")
        + tag.len();
    data[at] = if data[at] == b'0' { b'1' } else { b'0' };
    txn.put(m0::TableId::Episode, key.as_bytes(), &data)
        .expect("write altered trace");
    txn.commit().expect("commit");
    drop(ledger);
    let (code, _, observed, _) = refusal(export(&dir, &run, "false.html", &[]));
    assert_eq!(code, "FROB-REF-802");
    assert!(observed.contains("chunk 0"), "{observed}");
    assert!(!dir.join("exports").exists());
}

#[test]
fn different_friction_and_escaping_output_paths_are_refused() {
    let dir = scratch();
    let a = slider_run(&dir, "flat:0.4");
    let b = slider_run(&dir, "flat:0.8");
    let mismatch = refusal(export(&dir, &a, "both.html", &[("compare", &b)]));
    assert_eq!(mismatch.1, "/compare");
    assert!(!dir.join("exports").exists());
    let selected = export(&dir, &a, "same.html", &[("compare", &a)]).expect("same world");
    assert_eq!(
        at(result(&selected), "runs").as_array().expect("two").len(),
        2
    );
    let outside = scratch();
    std::os::unix::fs::symlink(&outside, dir.join("exports/link")).expect("link");
    for path in ["../escape.html", "link/escape.html"] {
        assert_eq!(refusal(export(&dir, &a, path, &[])).0, "FROB-REF-734");
    }
    assert!(!outside.join("escape.html").exists());
    assert!(!dir.join("escape.html").exists());
}

/// `frob telemetry energy` on a run in this folder.
fn energy_of(dir: &Path, run: &str, more: &[(&str, Tree)]) -> Result<Envelope, HandlerFault> {
    let mut args = vec![("run".to_owned(), text(run))];
    args.extend(more.iter().map(|(k, v)| ((*k).to_owned(), v.clone())));
    crate::handlers::telemetry::energy::energy_at(&Tree::Obj(args), &dir.join("ledger.db"))
}

#[test]
fn a_run_with_motor_cards_says_later_where_its_energy_went() {
    let dir = scratch();
    let absent = format!("r:{}", "0".repeat(64));
    assert_eq!(refusal(energy_of(&dir, &absent, &[])).1, "/run");
    assert!(
        !dir.join("ledger.db").exists(),
        "a question makes no ledger"
    );

    let cards = [("motor_card", "hub-motor"), ("battery", "li-ion-24v")];
    let edits = [&FOUR_DRIVEN[..], &cards].concat();
    // The baseline course waits for half a second before it sets off.
    let seconds = [("seconds", "1.5")];
    let answer = drive(&dir, frob_design::Family::Cart, &edits, &seconds).expect("a cart");
    let driven = result(&answer);
    let entry = lookup("sim.run").unwrap();
    let schema = lookup_schema(entry.output_schema.as_str()).unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    schema.validate(driven).unwrap();

    // The motors cut each step of the contact profile into four, and nothing else of the run is another one.
    let ideal = drive(&dir, frob_design::Family::Cart, &FOUR_DRIVEN, &seconds).expect("a cart");
    let ideal = result(&ideal);
    let step = |of: &Tree| (at(of, "scene/step_s").clone(), number(of, "steps"));
    let of = |den: u32| Tree::Arr(vec![num(1), num(den)]);
    assert_eq!(step(ideal), (of(500), 750.));
    assert_eq!(step(driven), (of(2000), 3000.));
    for same in [
        "contact_profile/name",
        "contact_profile/digest",
        "controller/class",
        "controller/course",
        "controller/speed_m_s",
        "controller/terrain",
        "controller/timing",
    ] {
        let same = format!("scene/{same}");
        assert_eq!(at(driven, &same), at(ideal, &same), "{same}");
    }
    // A controller is named after the robot file that it was made for, and the cards are a part of that file.
    let id = |of: &Tree| string(of, "scene/controller/id").to_owned();
    assert_ne!(id(driven), id(ideal));
    let row = ContactProfiles::builtin().default_row();
    let fine = row.fine_failing_laws.as_ref().expect("measured");
    assert_ne!(fine, &row.failing_laws);
    for (of, laws) in [(ideal, &row.failing_laws), (driven, fine)] {
        assert_eq!(at(of, "scene/contact_profile/failing_laws"), &strings(laws));
    }
    let replay = replay_retained_scene(&dir, string(driven, "run"), "replay-motors");
    assert_eq!(string(&replay, "result/result"), "Bitwise");
    assert_eq!(at(&replay, "result/to"), at(driven, "steps"));

    let asked = energy_of(&dir, string(driven, "run"), &[]).expect("its account");
    let told = result(&asked);
    let schema = lookup_schema("frob.telemetry.energy.out/1").unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    schema.validate(told).unwrap();
    assert_eq!(string(told, "kind"), "run");
    let account = at(told, "account");
    assert_eq!(account, at(driven, "scene/motors/account"));
    assert_eq!(at(told, "note"), &Tree::Null);
    assert_eq!(at(told, "findings"), &Tree::Arr(Vec::new()));

    // The battery gave what the lines say went somewhere else, up to the residual.
    let Tree::Obj(lines) = at(account, "lines_j") else {
        panic!("{account:?}");
    };
    let sum: f64 = lines.iter().map(|(_, v)| v.as_f64().unwrap()).sum();
    let moved = number(account, "moved_j");
    assert!(moved > 0. && number(account, "drawn_j") > 0.);
    assert!(
        sum.abs() <= 0.01 * moved,
        "{sum} J of {moved} J are missing"
    );
    assert_eq!(at(account, "joints").as_array().unwrap().len(), 4);
    let lowest = number(account, "battery/lowest_bus_v");
    assert!(lowest < 29.4, "{lowest} V under a load: {account:?}");

    let world = refusal(energy_of(&dir, string(driven, "run"), &[("world", num(0))]));
    assert_eq!(
        (world.0.as_str(), world.1.as_str()),
        ("FROB-REF-802", "/world")
    );
    for unknown in [&absent, "r:19e2", "cell:19e2", "slider"] {
        let unknown = refusal(energy_of(&dir, unknown, &[]));
        assert_eq!(
            (unknown.0.as_str(), unknown.1.as_str()),
            ("FROB-REF-802", "/run")
        );
    }

    let ideal = slider_run(&dir, "flat");
    let ideal = energy_of(&dir, &ideal, &[]).expect("nothing to account for");
    schema.validate(result(&ideal)).unwrap();
    assert_eq!(at(result(&ideal), "account"), &Tree::Null);
    assert!(string(result(&ideal), "note").contains("ideal"));
}

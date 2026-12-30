//! `frob sim run` with contact: a robot from the catalog or a file, on a floor (RC2-01, ADR-WS-12).

#[cfg(test)]
#[path = "scene_tests.rs"]
pub(super) mod tests;

#[path = "motors.rs"]
pub(in crate::handlers) mod motors;
#[path = "trace.rs"]
mod trace;
pub(in crate::handlers) use trace::{
    Restored, access, motor_cards, reconstruct_scene_kernel, replay_for_export, retained_blob,
    source_row,
};

use std::borrow::Cow;
use std::collections::VecDeque;
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use frob_actuate::card::run::Cards;
use frob_chronicle::m0::{self, SceneManifest};
use frob_chronicle::replay::{RetainedDesign, SceneSource};
use frob_control::baseline::Timing;
use frob_core::canon::CanonicalBytes;
use frob_core::id::{Blake3, hash_blob};
use frob_core::json::INT53_MAX;
use frob_core::motor::step_parts;
use frob_core::stack::BUILT_UNDER;
use frob_design::Design;
use frob_fsim::motor::MotorStart;
use frob_fsim::referee::batch::{BatchControl, Draw};
use frob_fsim::referee::profile::{ContactProfile, ContactProfiles, ProfileRow};
use frob_fsim::referee::scene::{
    FLOOR_PRIORITY, FrictionSource, GroundFriction, LinkMotion, RefereeScene, SERVO_DAMPING_TIME_S,
    SERVO_FULL_EFFORT_AT, SceneFacts, SceneOptions, SceneRobot,
};
use frob_fsim::referee::{Rational, RefereeRefusal, RefereeRefusalKind};

use super::referee::{
    Begun, Produced, RunIdentity, bad_input, begin, chunk_ranges, exact_fraction, finish_outcome,
    foundation_pin, peek_existing, reduced, steps_of,
};
use super::stack_guard::{num, object, text, unmapped};
use super::{HandlerFault, argument_fields, refused};
use crate::dispatch::{DispatchCx, HandlerContext, Preflight, ResolvedRequest};
use crate::envelope::{Envelope, Tree};
#[cfg(test)]
use crate::handlers::documents::{MAX_FILE_BYTES, MAX_PATH_BYTES};
use crate::handlers::{
    control::auto::{AUTO, Baseline, Control, Decides},
    design,
    scene::Terrain,
};

/// Friction of the floor that `--scene flat` adds.
pub(in crate::handlers) const FLOOR_FRICTION: f64 = 0.8;

/// What a run puts under a robot, in place of the surroundings of its own file.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::handlers) enum Floor {
    /// A level floor at the height of the robot's lowest point, with this friction.
    Level(f64),
    /// A generated world, which starts below the robot's first link and leads along x.
    World(Arc<Terrain>),
}

impl Floor {
    /// What `--scene` names: `flat`, `flat:<friction>` or a world file below `root`.
    pub(in crate::handlers) fn named(root: &Path, scene: &str) -> Result<Self, HandlerFault> {
        if scene == "flat" {
            return Ok(Self::Level(FLOOR_FRICTION));
        }
        let Some(value) = scene.strip_prefix("flat:") else {
            return Ok(Self::World(Arc::new(Terrain::read(root, scene)?)));
        };
        // Reject overflow and a positive decimal that underflows to zero.
        value
            .parse::<f64>()
            .ok()
            .filter(|mu| mu.is_finite() && *mu >= 0.0)
            .filter(|mu| *mu != 0.0 || value.bytes().all(|b| matches!(b, b'0' | b'.')))
            .map(Self::Level)
            .ok_or_else(|| {
                bad_input(
                    "scene",
                    scene,
                    "flat or flat:<finite non-negative friction>",
                )
            })
    }

    /// Of a world, that of the floor beside everything that states its own.
    pub(in crate::handlers) fn friction(&self) -> f64 {
        match self {
            Self::Level(friction) => *friction,
            Self::World(terrain) => terrain.world.friction(),
        }
    }
}

/// A generated world, and the place under the robot where it starts.
type Placed = (Arc<Terrain>, [f64; 3]);

fn recipe(world: Option<&Placed>) -> Option<&str> {
    world.map(|(terrain, _)| terrain.recipe())
}
pub(in crate::handlers) const NO_HOLD: &str =
    "no hold with --controller auto, which sets the robot's pose itself";
/// The support force is averaged over this much time at the end of the run.
const SUPPORT_WINDOW_S: f64 = 0.5;

struct CheckedScene {
    design: String,
    document: Tree,
    retained: Option<RetainedDesign>,
    is_mjcf: bool,
    name: String,
    model_id: String,
    pin: String,
    hold: Option<String>,
    scene: RefereeScene,
    control: Control,
    baseline: Option<Arc<Baseline>>,
    ground: Option<(f64, f64, i32)>,
    world: Option<Placed>,
    servos: bool,
    powered: Option<motors::Powered>,
    profile: &'static ProfileRow,
    facts: SceneFacts,
    num_s: i64,
    den_s: i64,
    h: Rational,
    seconds: String,
    steps: i64,
    seed: u64,
    start_digest: String,
    named: Vec<(String, f64)>,
    run_digest: Blake3,
    base: String,
    start: LinkMotion,
    ledger: PathBuf,
}

enum SceneOrReplay {
    Checked(Box<CheckedScene>),
    Replay(Box<Envelope>),
}

pub(super) fn prepare_run(
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let meter = ctx.meter();
    match prepare_at(req, meter.path(), Path::new("."))? {
        SceneOrReplay::Replay(env) => Ok(Preflight::Replay(env)),
        SceneOrReplay::Checked(checked) => {
            Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
                finish_scene(cx, req, *checked)
            })))
        }
    }
}

/// Run with the ledger at `ledger`, reading robot files below `root`.
#[cfg(test)]
fn execute_at(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    ledger: &Path,
    root: &Path,
) -> Result<Envelope, HandlerFault> {
    match prepare_at(req, ledger, root)? {
        SceneOrReplay::Replay(env) => Ok(*env),
        SceneOrReplay::Checked(checked) => finish_scene(cx, req, *checked),
    }
}

fn prepare_at(
    req: &ResolvedRequest,
    ledger: &Path,
    root: &Path,
) -> Result<SceneOrReplay, HandlerFault> {
    let string = |name| req.args.get(name).and_then(Tree::as_str);
    if string("perturb_ulp").is_some() {
        return Err(bad_input(
            "perturb_ulp",
            "q0",
            "a run of g1 without scene and hold",
        ));
    }
    let design = string("design").unwrap_or_default();
    let robot = SceneRobot::ALL.into_iter().find(|r| r.as_str() == design);
    let floor = string("scene")
        .map(|scene| Floor::named(root, scene))
        .transpose()?;
    let hold = string("hold");
    let auto = string("controller") == Some(AUTO);
    if auto && let Some(hold) = hold {
        return Err(bad_input("hold", hold, NO_HOLD));
    }
    // A baseline controller is made for a robot on a level floor.
    let floor = floor.or(auto.then_some(Floor::Level(FLOOR_FRICTION)));
    let floor = floor.as_ref();
    let profile = contact_profile(string("contact_profile"))?;
    let (input, document) = match robot {
        Some(robot) => (RobotInput::catalog(robot)?, Tree::Null),
        None => {
            let opened = design::open(root, design, "design")?;
            let document = design::metadata(&opened)?;
            (RobotInput::document(opened, floor.is_some())?, document)
        }
    };
    let parts = step_parts(profile.profile.step_s(), input.longest_step_s()?);
    let options = cut(&profile.profile, parts)?;
    let baseline = match floor {
        Some(floor) if auto => Some(input.baseline(floor, &profile.profile, parts)?),
        _ => None,
    };
    let Prepared {
        mut scene,
        control,
        ground,
        world,
        servos,
    } = match baseline {
        Some(_) => input.standing(floor, &options, None)?,
        None => input.prepare(floor, hold, &options)?,
    };
    let powered = input.power(&mut scene, MotorStart::default())?;
    let retained = input.retained()?;
    let RobotInput {
        name,
        model_id,
        is_mjcf,
        ..
    } = input;

    let facts = scene.facts().clone();
    // The contact profile fixes the step (RC2-12), and motors may cut it into parts; a file that asks for another one
    // gets an import note saying so.
    let (num_s, den_s, h) = step_length(facts.step_s)?;
    let profile_digest = profile.profile.digest();
    let seconds = string("seconds").unwrap_or("2");
    let steps = steps_of(seconds, (num_s as u128, den_s as u128)).ok_or_else(|| {
        bad_input(
            "seconds",
            seconds,
            &format!("a whole number of steps of {num_s}/{den_s} s"),
        )
    })?;
    let seed = string("seed").unwrap_or("0");
    let seed = seed
        .parse()
        .map_err(|_| bad_input("seed", seed, "a decimal u64 string"))?;
    let base = facts
        .link_names
        .first()
        .ok_or_else(|| bad_input("design", design, "a robot with at least one moving body"))?
        .clone();
    let control = Control::new(&mut scene, control, baseline.as_ref(), steps as f64)
        .map_err(|r| fault("design", &r))?;
    let named = control.named(&facts.controls);
    let start = scene.link_motion(&base).map_err(|r| fault("design", &r))?;

    let start_digest = scene.state_digest();
    let pin = foundation_pin()?;
    let manifest = SceneManifest {
        design: &name,
        model_id: &model_id,
        foundation_pin: &pin,
        step: (num_s, den_s),
        steps,
        seed,
        cone: facts.cone.as_str(),
        contact_profile: (&profile.profile.name, &profile_digest),
        ground,
        world: recipe(world.as_ref()),
        start_digest: &start_digest,
        control: &named,
        controller: control.identity(),
        servo: servos.then_some((SERVO_FULL_EFFORT_AT, SERVO_DAMPING_TIME_S)),
        motors: powered.as_ref().map(|p| p.digest.as_str()),
        stack: BUILT_UNDER,
    };
    let run_digest = manifest.digest().map_err(unmapped)?;
    let run = RunIdentity {
        digest: run_digest,
        model_id: &model_id,
        seed,
        stack: BUILT_UNDER,
    };
    if let Some(replayed) = peek_existing(req, ledger, &run)? {
        return Ok(SceneOrReplay::Replay(replayed));
    }
    Ok(SceneOrReplay::Checked(Box::new(CheckedScene {
        design: design.to_owned(),
        document,
        retained,
        is_mjcf,
        name,
        model_id,
        pin,
        hold: hold.map(str::to_owned),
        scene,
        control,
        baseline,
        ground,
        world,
        servos,
        powered,
        profile,
        facts,
        num_s,
        den_s,
        h,
        seconds: seconds.to_owned(),
        steps,
        seed,
        start_digest,
        named,
        run_digest,
        base,
        start,
        ledger: ledger.to_path_buf(),
    })))
}

fn finish_scene(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    checked: CheckedScene,
) -> Result<Envelope, HandlerFault> {
    finish_outcome(cx, finish_scene_inner(cx, req, checked))
}

fn finish_scene_inner(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    checked: CheckedScene,
) -> Result<Envelope, HandlerFault> {
    let CheckedScene {
        design,
        document,
        retained,
        is_mjcf,
        name,
        model_id,
        pin,
        hold,
        mut scene,
        mut control,
        baseline,
        ground,
        world,
        servos,
        powered,
        profile: profile_row,
        facts,
        num_s,
        den_s,
        h,
        seconds,
        steps,
        seed,
        start_digest,
        named,
        run_digest,
        base,
        start,
        ledger,
    } = checked;
    let (profile_name, profile_digest) = (&profile_row.profile.name, profile_row.profile.digest());
    let (failing_laws, defects) = profile_row.known_at(h);
    let manifest = SceneManifest {
        design: &name,
        model_id: &model_id,
        foundation_pin: &pin,
        step: (num_s, den_s),
        steps,
        seed,
        cone: facts.cone.as_str(),
        contact_profile: (profile_name, &profile_digest),
        ground,
        world: recipe(world.as_ref()),
        start_digest: &start_digest,
        control: &named,
        controller: baseline.as_deref().map(Baseline::identity),
        servo: servos.then_some((SERVO_FULL_EFFORT_AT, SERVO_DAMPING_TIME_S)),
        motors: powered.as_ref().map(|p| p.digest.as_str()),
        stack: BUILT_UNDER,
    };
    let run = RunIdentity {
        digest: run_digest,
        model_id: &model_id,
        seed,
        stack: BUILT_UNDER,
    };
    let record = match begin(cx, req, &ledger, &run)? {
        Begun::New(record) => record,
        Begun::Replayed(envelope) => return Ok(*envelope),
    };

    let trace = m0::new_trace(m0::unix_ms()).map_err(unmapped)?;
    let clock = std::time::Instant::now();
    let gravity = facts.gravity_m_s2;
    let g = gravity.iter().map(|x| x * x).sum::<f64>().sqrt();
    let up = if g > 0.0 {
        gravity.map(|x| -x / g)
    } else {
        [0.0, 0.0, 1.0]
    };
    let step_s = facts.step_s;
    let window = ((SUPPORT_WINDOW_S / step_s) as i64).clamp(1, steps) as usize;
    let mut support = VecDeque::with_capacity(window);
    let mut totals = Totals::default();
    let mut chunks = Vec::new();
    let mut completed = 0;
    let mut final_digest = String::new();
    for (index, (begin, end)) in chunk_ranges(steps).enumerate() {
        if cx.admission_expired() {
            break;
        }
        for i in begin..end {
            let step = control.step(&mut scene, h).map_err(|mut r| {
                r.reason = format!("step {} of {steps}: {}", i + 1, r.reason);
                fault("design", &r)
            })?;
            if support.len() == window {
                support.pop_front();
            }
            support.push_back(dot(scene.support_force_n(), up));
            if let Some(actual) = scene.ground_friction() {
                totals.friction = Some(totals.friction.map_or(actual, |old| old.combine(actual)));
            }
            totals.contacts_end = step.contacts;
            totals.contacts_most = totals.contacts_most.max(step.contacts);
            totals.merged += step.contacts_merged;
            totals.kinetic = step.energy.kinetic;
            totals.external_work += step.energy.external_work;
            totals.dissipated += step.energy.dissipated;
            totals.numerical_loss += step.energy.numerical_loss;
            totals.residual = totals.residual.max(step.energy.residual.abs());
        }
        completed = end;
        final_digest = scene.state_digest();
        chunks.push(object([
            ("index", num(index)),
            ("tick_range", Tree::Arr(vec![num(begin), num(end)])),
            ("state_digest", text(&final_digest)),
        ]));
        if cx.is_cancelled() {
            break;
        }
    }
    if cx.admission_expired() {
        return record.budget_stop(
            cx,
            req,
            &run,
            trace,
            m0::unix_ms(),
            u64::try_from(completed).unwrap_or(0),
        );
    }
    let cancelled = completed < steps;
    let wall_s = clock.elapsed().as_secs_f64();
    let end = scene.link_motion(&base).map_err(|r| fault("design", &r))?;
    control.end(&mut scene).map_err(|r| fault("design", &r))?;

    let mean_force = support.iter().sum::<f64>() / support.len() as f64;
    let weight = facts.mass_kg * g;
    let (from, to) = (dot(start.position_m, up), dot(end.position_m, up));
    let cos_tilt = dot(into_body(start.quat_wxyz, up), into_body(end.quat_wxyz, up));
    let mut observed = object([
        ("design", text(&name)),
        ("design_document", document),
        ("links", num(facts.links)),
        ("nq", num(facts.nq)),
        ("nv", num(facts.nv)),
        ("mass_kg", num(facts.mass_kg)),
        (
            "gravity_m_s2",
            Tree::Arr(gravity.into_iter().map(num).collect()),
        ),
        ("step_s", Tree::Arr(vec![num(num_s), num(den_s)])),
        ("cone", text(facts.cone.as_str())),
        (
            "contact_profile",
            object([
                ("name", text(profile_name)),
                ("digest", text(&profile_digest)),
                ("failing_laws", strings(failing_laws)),
                ("defects", strings(&defects)),
            ]),
        ),
        (
            "ground",
            ground.map_or(Tree::Null, |(height, friction, _)| {
                let (solved, source) = match totals.friction {
                    Some(actual) => (
                        object([("least", num(actual.least)), ("most", num(actual.most))]),
                        text(match actual.decided_by {
                            FrictionSource::Floor => "floor",
                            FrictionSource::Robot => "robot",
                            FrictionSource::Both => "both",
                        }),
                    ),
                    None => (Tree::Null, Tree::Null),
                };
                object([
                    ("height_m", num(height)),
                    ("friction", num(friction)),
                    ("solved_friction", solved),
                    ("decided_by", source),
                ])
            }),
        ),
        (
            "servos",
            if servos {
                object([
                    ("full_effort_at", num(SERVO_FULL_EFFORT_AT)),
                    ("damping_time_s", num(SERVO_DAMPING_TIME_S)),
                ])
            } else {
                Tree::Null
            },
        ),
        (
            "control",
            Tree::Obj(named.iter().map(|(n, v)| (n.clone(), num(v))).collect()),
        ),
        (
            "support",
            object([
                ("window_s", num(support.len() as f64 * step_s)),
                ("mean_force_n", num(mean_force)),
                ("weight_n", num(weight)),
                (
                    "share_of_weight",
                    if weight > 0.0 {
                        num(mean_force / weight)
                    } else {
                        Tree::Null
                    },
                ),
            ]),
        ),
        (
            "base",
            object([
                ("link", text(&base)),
                ("height_start_m", num(from)),
                ("height_end_m", num(to)),
                ("rise_m", num(to - from)),
                (
                    "displacement_xy_m",
                    num((end.position_m[0] - start.position_m[0])
                        .hypot(end.position_m[1] - start.position_m[1])),
                ),
                (
                    "tilt_change_deg",
                    num(cos_tilt.clamp(-1.0, 1.0).acos().to_degrees()),
                ),
            ]),
        ),
        (
            "contacts",
            object([
                ("end", num(totals.contacts_end)),
                ("most", num(totals.contacts_most)),
                ("merged", num(totals.merged)),
            ]),
        ),
        (
            "energy_j",
            object([
                ("kinetic_end", num(totals.kinetic)),
                ("external_work", num(totals.external_work)),
                ("dissipated", num(totals.dissipated)),
                ("numerical_loss", num(totals.numerical_loss)),
                ("largest_step_residual", num(totals.residual)),
            ]),
        ),
    ]);
    if let (Tree::Obj(members), Some(baseline), Some((drive, _))) =
        (&mut observed, &baseline, control.drive())
    {
        members.push(("controller".into(), baseline.describe()));
        members.push(("drive".into(), drive));
    }
    if let (Tree::Obj(members), Some(powered), Some(account)) =
        (&mut observed, &powered, scene.energy_account())
    {
        members.push(("motors".into(), powered.answer(account)));
    }
    let note = |kind: &str, item: &str, detail: &str| {
        object([
            ("kind", text(kind)),
            ("item", text(item)),
            ("detail", text(detail)),
        ])
    };
    let mut notes: Vec<_> = scene
        .import_notes()
        .iter()
        .map(|n| note(n.kind, &n.item, &n.detail))
        .collect();
    if let (Tree::Obj(members), Some((terrain, at)), Some((_, _, priority))) =
        (&mut observed, &world, ground)
    {
        members.push(("world".into(), terrain.placed(*at, priority)));
        notes.extend(raised(priority).map(|detail| note("priority-raised", "world", &detail)));
    }
    let import_loss = Tree::Arr(notes);
    let findings = if cancelled {
        vec![object([
            ("code", text("cancelled")),
            ("last_completed_chunk", num(chunks.len() - 1)),
        ])]
    } else {
        Vec::new()
    };
    let (sim_n, sim_d) = reduced(completed as u128 * num_s as u128, den_s as u128)
        .ok_or_else(|| unmapped("a run has at least one step"))?;
    let mut argv = vec!["frob", "sim", "run", &design, "--tier", "referee"];
    argv.extend(["--seconds", &seconds]);
    let seed_text = seed.to_string();
    argv.extend(["--seed", &seed_text, "--worlds", "1"]);
    if let Some(name) = req.args.get("scene").and_then(Tree::as_str) {
        argv.extend(["--scene", name]);
    }
    if let Some(hold) = hold.as_deref() {
        argv.extend(["--hold", hold]);
    }
    if matches!(control, Control::Auto(_)) {
        argv.extend(["--controller", AUTO]);
    }
    if let Some(name) = req.args.get("contact_profile").and_then(Tree::as_str) {
        argv.extend(["--contact-profile", name]);
    }
    argv.push("--json");
    let argv = argv.into_iter().map(text).collect();
    let produced = Produced {
        source: Some(SceneSource {
            design: &name,
            retained: retained.as_ref(),
            is_mjcf,
            hold: hold.as_deref(),
        }),
        trace,
        end_ms: m0::unix_ms(),
        steps: completed,
        cancelled,
        sim_seconds: Tree::Arr(vec![num(sim_n), num(sim_d)]),
        chunks,
        final_digest: &final_digest,
        observables: observed,
        findings,
    };
    let run_id = format!("r:{}", run.digest);
    let row = |state: &str| manifest.run_row(&run_id, state);
    record.commit(cx, req, &run, produced, row, |recorded| {
        object([
            ("run", text(&run_id)),
            ("trace", text(trace)),
            ("final_state_digest", text(&final_digest)),
            ("chunks", recorded.chunks),
            ("steps", num(completed)),
            ("sim_seconds", recorded.sim_seconds),
            // No reference digest exists for these runs.
            ("oracle_match", text("no-fixture")),
            ("rollout_match", text("no-fixture")),
            (
                "outcome",
                text(if cancelled { "cancelled" } else { "completed" }),
            ),
            ("reproduced", Tree::Bool(recorded.reproduced)),
            ("recorded_command", Tree::Arr(argv)),
            ("execution_authorized", Tree::Bool(false)),
            ("hardware_safety_signoff", Tree::Bool(false)),
            ("sim_to_real_certified", Tree::Bool(false)),
            ("scene", recorded.observables),
            ("import_loss", import_loss),
            (
                "wall_s_per_sim_s",
                num(wall_s / (completed as f64 * step_s)),
            ),
            ("findings", recorded.findings),
        ])
    })
}

#[derive(Default)]
struct Totals {
    friction: Option<GroundFriction>,
    contacts_end: usize,
    contacts_most: usize,
    merged: usize,
    kinetic: f64,
    external_work: f64,
    dissipated: f64,
    numerical_loss: f64,
    residual: f64,
}

/// The profile `--contact-profile` names, else the registry's default. `sim run` names no laws
/// (RC2-12, step 4), so every profile of the registry may run; its answer lists the laws it fails.
pub(in crate::handlers) fn contact_profile(
    named: Option<&str>,
) -> Result<&'static ProfileRow, HandlerFault> {
    ContactProfiles::builtin()
        .resolve(named, &[])
        .map_err(|e| match named {
            Some(name) => bad_input(
                "contact_profile",
                name,
                "a contact profile of registries/contact_profiles.toml",
            ),
            None => unmapped(e),
        })
}

/// A contact profile whose step is cut into `parts`. Nothing else of it changes.
pub(super) fn cut(profile: &ContactProfile, parts: u32) -> Result<SceneOptions, HandlerFault> {
    let step = Rational::new(profile.step.num(), profile.step.den() * u64::from(parts));
    Ok(SceneOptions {
        profile: ContactProfile {
            step: step.ok_or_else(|| unmapped("a step of zero"))?,
            ..profile.clone()
        },
        ..SceneOptions::default()
    })
}

/// The registry row of the profile a run was solved with, so that the answer can print the laws it
/// fails (RC2-12). A run's profile always comes from the registry; one that does not is a fault.
fn registry_row(name: &str, digest: &str) -> Result<&'static ProfileRow, HandlerFault> {
    ContactProfiles::builtin()
        .get(name)
        .filter(|row| row.profile.digest() == digest)
        .ok_or_else(|| {
            unmapped(format!(
                "contact profile `{name}` ({digest}) is not a registry row"
            ))
        })
}

pub(super) fn strings(items: &[String]) -> Tree {
    Tree::Arr(items.iter().map(text).collect())
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// `v` given in world axes, in the axes of a body with orientation `q`.
pub(in crate::handlers) fn into_body([w, x, y, z]: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let columns = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + w * z),
            2.0 * (x * z - w * y),
        ],
        [
            2.0 * (x * y - w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + w * x),
        ],
        [
            2.0 * (x * z + w * y),
            2.0 * (y * z - w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];
    columns.map(|column| dot(column, v))
}

/// The contact profile's step as an exact fraction of a second.
pub(in crate::handlers) fn step_length(step_s: f64) -> Result<(i64, i64, Rational), HandlerFault> {
    exact_fraction(&step_s.to_string())
        .filter(|&(n, d)| n <= INT53_MAX as u128 && d <= INT53_MAX as u128)
        .map(|(n, d)| (n as i64, d as i64, Rational::from_raw(n as u64, d as u64)))
        .filter(|(_, _, h)| h.to_f64() == Some(step_s))
        .ok_or_else(|| {
            bad_input(
                "design",
                &format!("a step of {step_s} s"),
                "a positive step length with a short decimal form",
            )
        })
}

/// Says so if a robot's own contact priorities made those of its world rise.
pub(super) fn raised(priority: i32) -> Option<String> {
    (priority > FLOOR_PRIORITY).then(|| {
        format!(
            "the robot states contact priority {}, so the world has {priority} instead of {FLOOR_PRIORITY} and its friction decides",
            priority - 1
        )
    })
}

enum Body {
    Xml {
        text: Cow<'static, str>,
        stands: bool,
    },
    External(Box<design::External>),
}

/// Run and replay derive both the model identity and scene from the same
/// in-memory input. A file could change between two opens. A design may
/// change without changing its compiled XML (for example a contact edit).
pub(in crate::handlers) struct RobotInput {
    name: String,
    pub(in crate::handlers) model_id: String,
    is_mjcf: bool,
    body: Body,
    canonical: Option<CanonicalBytes>,
    /// How often a baseline controller of this robot decides.
    pub(in crate::handlers) decides: Decides,
    /// Radius of a walker's feet, if its document states one.
    pub(in crate::handlers) foot_radius_m: Option<f64>,
    /// The cards of its motors. `None` if all its drives are ideal.
    pub(in crate::handlers) motors: Option<Arc<Cards>>,
}

fn model_identity(hash: Blake3, mjcf: bool, id: Option<String>) -> Result<String, HandlerFault> {
    let mut fields = vec![
        ("file".into(), text(hash)),
        ("format".into(), text(if mjcf { "mjcf" } else { "urdf" })),
    ];
    if let Some(id) = id {
        fields.push(("design_id".into(), text(id)));
    }
    let bytes = Tree::Obj(fields).to_canonical().map_err(unmapped)?;
    Ok(format!("m:{}", hash_blob(bytes.as_bytes())))
}

impl RobotInput {
    pub(in crate::handlers) fn catalog(robot: SceneRobot) -> Result<Self, HandlerFault> {
        let (xml, is_mjcf) = robot.file();
        Ok(Self {
            name: robot.as_str().to_owned(),
            model_id: model_identity(hash_blob(xml.as_bytes()), is_mjcf, None)?,
            is_mjcf,
            body: Body::Xml {
                text: Cow::Borrowed(xml),
                stands: robot == SceneRobot::G1,
            },
            canonical: None,
            decides: Decides::IMPORTED,
            foot_radius_m: None,
            motors: None,
        })
    }

    /// Prior to RC2-10 the model identity bound only file bytes and format.
    fn legacy(xml: String, is_mjcf: bool) -> Result<Self, HandlerFault> {
        let hash = hash_blob(xml.as_bytes());
        Ok(Self {
            name: format!("file:{hash}"),
            model_id: model_identity(hash, is_mjcf, None)?,
            is_mjcf,
            body: Body::Xml {
                text: Cow::Owned(xml),
                stands: false,
            },
            canonical: None,
            decides: Decides::IMPORTED,
            foot_radius_m: None,
            motors: None,
        })
    }

    pub(in crate::handlers) fn document(
        opened: design::Opened,
        world_supplied: bool,
    ) -> Result<Self, HandlerFault> {
        let id = opened.design.id().map_err(design::refuse)?;
        let canonical = opened.design.canonical_bytes().map_err(design::refuse)?;
        let foot_radius_m = opened.design.number("foot_radius");
        let (hash, is_mjcf, body, decides) = if let Some(file) = opened.external {
            // The retained document includes any native surroundings. When a
            // named world replaces them, hash exactly the XML used by the solve.
            (
                hash_blob(file.source.xml(world_supplied).as_bytes()),
                file.source.format == "mjcf",
                Body::External(Box::new(file)),
                Decides::IMPORTED,
            )
        } else {
            return Self::template(&opened.design, &opened.cards);
        };
        Ok(Self {
            name: format!("file:{hash}"),
            model_id: model_identity(hash, is_mjcf, Some(id.to_string()))?,
            is_mjcf,
            body,
            canonical: Some(canonical),
            decides,
            foot_radius_m,
            motors: motors::read(&opened.design, &opened.cards)?,
        })
    }

    /// A template with its rated payload on it. `cards` are the card files that it names.
    pub(in crate::handlers) fn template(
        design: &Design,
        cards: &motors::Files,
    ) -> Result<Self, HandlerFault> {
        let robot = design.compile(true).map_err(design::refuse)?;
        let id = design.id().map_err(design::refuse)?;
        let xml = robot
            .mjcf()
            .map_err(|e| bad_input("design", &e, "a physical model"))?;
        let hash = hash_blob(xml.as_bytes());
        Ok(Self {
            name: format!("file:{hash}"),
            model_id: model_identity(hash, true, Some(id.to_string()))?,
            is_mjcf: true,
            body: Body::Xml {
                text: Cow::Owned(xml),
                stands: true,
            },
            canonical: Some(design.canonical_bytes().map_err(design::refuse)?),
            decides: Decides::Design(Timing {
                period_s: robot.components.control_period_s,
                delay_s: robot.components.control_delay_s,
            }),
            foot_radius_m: design.number("foot_radius"),
            motors: motors::read(design, cards)?,
        })
    }

    pub(in crate::handlers) const fn is_mjcf(&self) -> bool {
        self.is_mjcf
    }

    /// Whether the robot gets a level floor when no world is named. A file from elsewhere has its own surroundings.
    pub(in crate::handlers) const fn stands_on_a_floor(&self) -> bool {
        matches!(self.body, Body::Xml { .. }) && self.canonical.is_some()
    }

    /// The document and its meshes, as a ledger keeps them. A robot of the catalog comes with the program.
    pub(in crate::handlers) fn retained(&self) -> Result<Option<RetainedDesign>, HandlerFault> {
        let Some(document) = self.canonical.clone() else {
            return Ok(None);
        };
        let cards = self.motors.as_deref().map(motors::retained).transpose()?;
        Ok(Some(RetainedDesign {
            document,
            meshes: match &self.body {
                Body::External(file) => file.assets.clone(),
                Body::Xml { .. } => Default::default(),
            },
            cards: cards.flatten(),
        }))
    }

    /// The longest step in seconds that the motors of this robot allow. Ideal drives allow any.
    pub(in crate::handlers) fn longest_step_s(&self) -> Result<f64, HandlerFault> {
        let Some(cards) = &self.motors else {
            return Ok(f64::INFINITY);
        };
        let longest = cards.longest_step().map_err(|f| motors::refuse(&f))?;
        Ok(longest.value())
    }

    /// The baseline controller of this robot for a run whose steps are cut into `parts`. It is made for ideal drives at
    /// the step of the profile, and so its gains do not depend on the motors.
    pub(super) fn baseline(
        &self,
        floor: &Floor,
        profile: &ContactProfile,
        parts: u32,
    ) -> Result<Arc<Baseline>, HandlerFault> {
        let made = Baseline::new(self, floor, &cut(profile, 1)?)?;
        if parts == 1 {
            return Ok(made);
        }
        let step_s = cut(profile, parts)?.profile.step_s();
        Ok(made.told(floor, self.foot_radius_m, step_s))
    }

    /// Gives the robot its motors, once its scene stands as the run starts and before a controller reads its limits. A
    /// robot with ideal drives stays as it is.
    pub(in crate::handlers) fn power(
        &self,
        scene: &mut RefereeScene,
        start: MotorStart,
    ) -> Result<Option<motors::Powered>, HandlerFault> {
        let cards = self.motors.as_ref();
        cards
            .map(|cards| motors::Powered::new(cards, scene, start))
            .transpose()
    }

    /// The robot in its `home` pose, or as its file sets it down if it has none, for a controller to start from.
    pub(in crate::handlers) fn standing(
        &self,
        floor: Option<&Floor>,
        options: &SceneOptions,
        draw: Option<Draw>,
    ) -> Result<Prepared, HandlerFault> {
        let hold = Some("home");
        let scene = match (&self.body, draw) {
            (Body::Xml { text, .. }, None) => {
                return prepare_with_options(text, self.is_mjcf, true, floor, hold, options);
            }
            (Body::Xml { text, .. }, Some(draw)) => draw
                .load(text, self.is_mjcf, options)
                .map_err(|r| fault("design", &r))?,
            (Body::External(file), None) => file
                .source
                .load(true, &file.assets, options)
                .map_err(|e| unloadable("design", &e))?,
            (Body::External(file), Some(draw)) => file
                .source
                .load_draw(true, &file.assets, options, draw)
                .map_err(|e| unloadable("design", &e))?,
        };
        prepare_loaded(scene, true, floor, hold, draw)
    }

    fn prepare(
        &self,
        floor: Option<&Floor>,
        hold: Option<&str>,
        options: &SceneOptions,
    ) -> Result<Prepared, HandlerFault> {
        self.prepare_draw(floor, hold, options, None)
    }

    pub(in crate::handlers) fn prepare_draw(
        &self,
        floor: Option<&Floor>,
        hold: Option<&str>,
        options: &SceneOptions,
        draw: Option<Draw>,
    ) -> Result<Prepared, HandlerFault> {
        match &self.body {
            Body::Xml { text, stands } => {
                // A compiled family includes the rated payload and, absent a
                // selected world, stands on a flat surface with default friction.
                let flat = Floor::Level(FLOOR_FRICTION);
                let floor = floor.or_else(|| self.stands_on_a_floor().then_some(&flat));
                if let Some(draw) = draw {
                    let scene = draw
                        .load(text, self.is_mjcf, options)
                        .map_err(|r| fault("design", &r))?;
                    return prepare_loaded(scene, *stands, floor, hold, Some(draw));
                }
                prepare_with_options(text, self.is_mjcf, *stands, floor, hold, options)
            }
            Body::External(file) => {
                let scene = match draw {
                    Some(draw) => {
                        file.source
                            .load_draw(floor.is_some(), &file.assets, options, draw)
                    }
                    None => file.source.load(floor.is_some(), &file.assets, options),
                }
                .map_err(|e| unloadable("design", &e))?;
                prepare_loaded(scene, false, floor, hold, draw)
            }
        }
    }
}

/// A scene in its starting pose, and the constant control that goes with it.
pub(in crate::handlers) struct Prepared {
    pub(in crate::handlers) scene: RefereeScene,
    pub(in crate::handlers) control: Vec<f64>,
    /// Height, friction and priority of the added floor.
    pub(super) ground: Option<(f64, f64, i32)>,
    world: Option<Placed>,
    /// Whether servos were added, because the file has no controls of its own.
    servos: bool,
}

impl Prepared {
    /// Where the generated world under the robot starts.
    pub(in crate::handlers) fn origin(&self) -> Option<[f64; 3]> {
        self.world.as_ref().map(|(_, at)| *at)
    }
}

#[cfg(test)]
fn prepare(
    file: &str,
    is_mjcf: bool,
    stands_as_loaded: bool,
    floor: Option<f64>,
    hold: Option<&str>,
    profile: &ContactProfile,
) -> Result<Prepared, HandlerFault> {
    let options = SceneOptions {
        profile: profile.clone(),
        ..SceneOptions::default()
    };
    let floor = floor.map(Floor::Level);
    let floor = floor.as_ref();
    prepare_with_options(file, is_mjcf, stands_as_loaded, floor, hold, &options)
}

fn prepare_with_options(
    file: &str,
    is_mjcf: bool,
    stands_as_loaded: bool,
    floor: Option<&Floor>,
    hold: Option<&str>,
    options: &SceneOptions,
) -> Result<Prepared, HandlerFault> {
    let scene = if is_mjcf {
        RefereeScene::from_mjcf(file, options)
    } else {
        RefereeScene::from_urdf(file, options)
    }
    .map_err(|r| fault("design", &r))?;
    prepare_loaded(scene, stands_as_loaded, floor, hold, None)
}

fn prepare_loaded(
    mut scene: RefereeScene,
    stands_as_loaded: bool,
    floor: Option<&Floor>,
    hold: Option<&str>,
    draw: Option<Draw>,
) -> Result<Prepared, HandlerFault> {
    let own_controls = scene.facts().controls.len();
    let mut control = vec![0.0; own_controls];
    let mut servos = false;
    if let Some(hold) = hold {
        let refuse = |r: RefereeRefusal| fault("hold", &r);
        if hold == "home" {
            if let Some(stated) = scene.keyframe_control("home").map(<[f64]>::to_vec) {
                scene.apply_keyframe("home").map_err(refuse)?;
                // A keyframe without `ctrl` means 0 for every control.
                if !stated.is_empty() {
                    if stated.len() != own_controls {
                        return Err(bad_input(
                            "hold",
                            &format!("home, with {} control values", stated.len()),
                            &format!("one control value for each of the {own_controls} controls"),
                        ));
                    }
                    control = stated;
                }
            } else if !stands_as_loaded {
                return Err(bad_input(
                    "hold",
                    "home, which this file does not define",
                    "joint=value pairs, or a keyframe named home in the file",
                ));
            }
        } else if own_controls > 0 {
            return Err(bad_input(
                "hold",
                "joint values for a file with its own controls",
                "home, with the control values in the file's home keyframe",
            ));
        } else {
            scene.start_at(&joint_values(hold)?).map_err(refuse)?;
        }
        if own_controls == 0 {
            control = scene.add_effort_servos().map_err(refuse)?;
            servos = true;
        }
    }

    if let Some(draw) = draw {
        draw.apply_velocity(&mut scene)
            .map_err(|r| fault("task", &r))?;
    }
    let (mut ground, mut world) = (None, None);
    if let Some(floor) = floor {
        let named = match floor {
            Floor::Level(_) => "flat",
            Floor::World(_) => "a generated world",
        };
        if scene.has_fixed_shapes() {
            return Err(bad_input(
                "scene",
                &format!("{named}, for a file with its own surroundings"),
                "no scene argument, because the file brings its own floor or obstacles",
            ));
        }
        let refuse = |r: RefereeRefusal| fault("scene", &r);
        let height = scene.lowest_point_m().map_err(refuse)?.ok_or_else(|| {
            bad_input(
                "scene",
                &format!("{named}, for a robot without shapes"),
                "a robot whose file has collision shapes",
            )
        })?;
        let scale = draw.map_or(1.0, Draw::friction_scale);
        let friction = floor.friction() * scale;
        let priority = match floor {
            _ if frob_core::planted!(crate::planted::CATALOG, "nc-2692") => 0,
            Floor::Level(_) => FLOOR_PRIORITY,
            Floor::World(_) => scene.ground_priority(),
        };
        match floor {
            Floor::Level(_) => scene.add_ground_with_priority(height, friction, priority),
            Floor::World(terrain) => {
                let at = start_of(&mut scene, terrain, height)?;
                world = Some((Arc::clone(terrain), at));
                scene.add_fixed(&terrain.bodies(at, scale), priority)
            }
        }
        .map_err(refuse)?;
        ground = Some((height, friction, priority));
    }
    Ok(Prepared {
        scene,
        control,
        ground,
        world,
        servos,
    })
}

/// Where a world starts under this robot: below its first link, at the height of its lowest point.
fn start_of(
    scene: &mut RefereeScene,
    terrain: &Terrain,
    height: f64,
) -> Result<[f64; 3], HandlerFault> {
    let refuse = |r: RefereeRefusal| fault("scene", &r);
    let least = scene.profile().min_edge_radius_m;
    let sharpest = terrain.world.edges_m().map(|[smallest, _]| smallest);
    if let Some(radius) = sharpest.filter(|r| *r < least) {
        return Err(bad_input(
            "scene",
            &format!("a world with an edge radius of {radius} m"),
            &format!("at least {least} m at every edge, the limit of the contact profile"),
        ));
    }
    let base = scene.facts().link_names.first().cloned().ok_or_else(|| {
        bad_input(
            "design",
            "no moving body",
            "a robot with at least one moving body",
        )
    })?;
    let [x, y, _] = scene.link_motion(&base).map_err(refuse)?.position_m;
    let ahead = scene.reach_m([1., 0., 0.]).map_err(refuse)?.unwrap_or(x) - x;
    let free = terrain.world.approach_m();
    if ahead > free {
        return Err(bad_input(
            "scene",
            &format!("a robot that reaches {ahead} m ahead of `{base}`, where the world starts"),
            &format!("a world with a longer approach than its {free} m"),
        ));
    }
    Ok([x, y, height])
}

/// The one spelling of a hold: the joints by name, each value in its shortest form.
pub(in crate::handlers) fn one_spelling(hold: &str) -> Result<String, HandlerFault> {
    if hold == "home" {
        return Ok(hold.to_owned());
    }
    let mut joints = joint_values(hold)?;
    joints.sort_by_key(|(joint, _)| *joint);
    // Adding 0 takes the sign off a zero.
    let pairs = joints
        .iter()
        .map(|(joint, value)| format!("{joint}={}", value + 0.));
    Ok(pairs.collect::<Vec<_>>().join(","))
}

/// `joint=value,joint=value`, each joint once.
fn joint_values(hold: &str) -> Result<Vec<(&str, f64)>, HandlerFault> {
    let mut seen = std::collections::BTreeSet::new();
    hold.split(',')
        .map(|pair| {
            let (joint, value) = pair.split_once('=')?;
            let value: f64 = value.parse().ok()?;
            (!joint.is_empty() && value.is_finite() && seen.insert(joint)).then_some((joint, value))
        })
        .collect::<Option<_>>()
        .ok_or_else(|| {
            bad_input(
                "hold",
                hold,
                "home, or joint=value pairs separated by commas, each joint once",
            )
        })
}

/// A robot file that did not load. A limit keeps its two numbers and its unit; anything else is
/// told in its own words.
fn unloadable(argument: &str, refusal: &RefereeRefusal) -> HandlerFault {
    match refusal.kind {
        RefereeRefusalKind::Capacity { .. } => fault(argument, refusal),
        _ => bad_input(argument, &refusal.reason, "a robot the referee can load"),
    }
}

/// A refusal of the referee as a refusal of the argument that caused it.
pub(in crate::handlers) fn fault(argument: &str, refusal: &RefereeRefusal) -> HandlerFault {
    let mut fields = argument_fields(argument, &refusal.reason);
    match &refusal.kind {
        RefereeRefusalKind::Capacity {
            what,
            observed,
            required,
        } => {
            fields.observed = required.to_string();
            fields.required = format!("at most {observed}");
            fields.unit = (*what).into();
        }
        RefereeRefusalKind::Import { format } => {
            fields.observed = format!("{format} file");
            fields.required = "a file the referee can load".into();
        }
        RefereeRefusalKind::ContactPair { refused } => {
            fields.observed = refused.to_string();
            fields.required = "0".into();
            fields.unit = "pairs of shapes the engine cannot collide".into();
        }
        RefereeRefusalKind::UnknownName { what } => {
            fields.required = format!("the name of a {what} in the robot's file");
        }
        _ => fields.required = "a scene the referee can step".into(),
    }
    refused("FROB-REF-802", fields)
}

//! RC2-03. One sim.run handler serves both transports. The run manifest
//! identifies the experiment. Worker count, elapsed time and host load identify
//! an execution and are deliberately absent from the experiment.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use frob_chronicle::m0;
use frob_core::addr::WorldAddr;
use frob_core::id::{Blake3, hash_blob};
use frob_core::json::INT53_MAX;
use frob_core::motor::step_parts;
use frob_core::stack::BUILT_UNDER;
use frob_fsim::motor::MotorStart;
use frob_fsim::referee::batch::{
    BatchError, BatchInput, BatchRow, BatchStatus, Draw, Randomization, RefereeBatch,
};
use frob_fsim::referee::profile::ProfileRow;
use frob_fsim::referee::scene::{
    FLOOR_PRIORITY, SERVO_DAMPING_TIME_S, SERVO_FULL_EFFORT_AT, SceneOptions, SceneRobot,
};
use frob_fsim::referee::{Rational, RefereeRefusalKind};

use super::referee::{
    Begun, Produced, RunIdentity, bad_input, begin, finish_outcome, foundation_pin, peek_existing,
    reduced, steps_of,
};
use super::scene::{self, Floor, motors};
use super::stack_guard::{num, object, stack_identity_tree, text, unmapped};
use super::{DESIGNS, HandlerFault, is_robot_file, unavailable};
use crate::dispatch::{DispatchCx, HandlerContext, Preflight, ResolvedRequest};
use crate::envelope::{Envelope, RefusalFields, Tree};
use crate::envelope_meter::local::checked_batch_workers;
use crate::handlers::control::auto::{AUTO, Baseline, Control};
use crate::handlers::documents;

struct Model {
    name: String,
    id: String,
    body: scene::RobotInput,
    g1: bool,
    /// One controller, made for the design as it is written, drives it in every world.
    baseline: Option<Arc<Baseline>>,
    /// Contact priority of the floor under it.
    priority: Option<i32>,
}

impl Model {
    fn read(root: &Path, design: &str, world_supplied: bool) -> Result<Self, HandlerFault> {
        let robot = SceneRobot::ALL.into_iter().find(|r| r.as_str() == design);
        let body = if let Some(robot) = robot {
            scene::RobotInput::catalog(robot)?
        } else if is_robot_file(design) {
            let opened = crate::handlers::design::open(root, design, "design")?;
            scene::RobotInput::document(opened, world_supplied)?
        } else {
            return Err(bad_input("design", design, DESIGNS));
        };
        Ok(Self {
            name: design.to_owned(),
            id: body.model_id.clone(),
            body,
            g1: robot == Some(SceneRobot::G1),
            baseline: None,
            priority: None,
        })
    }

    fn load(
        &self,
        floor: Option<&Floor>,
        hold: Option<&str>,
        draw: Draw,
        options: &SceneOptions,
    ) -> Result<scene::Prepared, HandlerFault> {
        let mut prepared = match self.baseline {
            Some(_) => self.body.standing(floor, options, Some(draw))?,
            None => {
                let body = &self.body;
                body.prepare_draw(floor, hold, options, Some(draw))?
            }
        };
        self.body
            .power(&mut prepared.scene, MotorStart::default())?;
        Ok(prepared)
    }
}

fn digest(tree: &Tree) -> Result<Blake3, HandlerFault> {
    Ok(hash_blob(tree.to_canonical().map_err(unmapped)?.as_bytes()))
}

fn interval(v: [f64; 2]) -> Tree {
    Tree::Arr(v.into_iter().map(num).collect())
}

pub(in crate::handlers) fn settings(r: Randomization) -> Tree {
    object([
        ("friction_scale", interval(r.friction_scale)),
        ("mass_scale", interval(r.mass_scale)),
        ("velocity_delta", interval(r.velocity_delta)),
    ])
}

/// The batch accepts only the randomization subset of frob.task/1. In particular
/// it must never accept and silently discard another task's success conditions.
pub(in crate::handlers) fn read_task(
    root: &Path,
    task: Option<&str>,
) -> Result<(Randomization, Tree), HandlerFault> {
    let Some(path) = task else {
        return Ok((Randomization::default(), Tree::Null));
    };
    if !path.ends_with(".ftask") {
        return Err(bad_input("task", path, "a relative .ftask file"));
    }
    let file = documents::read_from(&documents::project(root, "task")?, path, "task")?;
    parse_task(path, file.as_bytes())
}

pub(in crate::handlers) fn parse_task(
    path: &str,
    file: &[u8],
) -> Result<(Randomization, Tree), HandlerFault> {
    let expected = "frob.task/1, the three false authorization flags and a randomization block";
    let invalid = |why: &str| bad_input("task", why, expected);
    let doc = Tree::parse(file).map_err(|e| invalid(&e.message))?;
    if doc.get("schema").and_then(Tree::as_str) != Some("frob.task/1")
        || doc.as_object().is_none_or(|obj| obj.len() != 5)
        || [
            "execution_authorized",
            "hardware_safety_signoff",
            "sim_to_real_certified",
        ]
        .iter()
        .any(|k| doc.get(k).and_then(Tree::as_bool) != Some(false))
    {
        return Err(invalid(path));
    }
    let block = doc
        .get("randomization")
        .and_then(Tree::as_object)
        .ok_or_else(|| invalid("missing randomization block"))?;
    let mut ranges = Randomization::default();
    for (field, value) in block {
        let target = match field.as_str() {
            "friction_scale" => &mut ranges.friction_scale,
            "mass_scale" => &mut ranges.mass_scale,
            "velocity_delta" => &mut ranges.velocity_delta,
            _ => {
                return Err(bad_input(
                    "task",
                    field,
                    "friction_scale, mass_scale or velocity_delta",
                ));
            }
        };
        let bad_range = || bad_input("task", field, "a pair [low, high] of finite numbers");
        let Some([lo, hi]) = value.as_array() else {
            return Err(bad_range());
        };
        *target = [
            lo.as_f64().ok_or_else(bad_range)?,
            hi.as_f64().ok_or_else(bad_range)?,
        ];
    }
    ranges.validate().map_err(|e| {
        bad_input(
            "task",
            &e.reason,
            "finite ordered ranges and positive multipliers",
        )
    })?;
    Ok((ranges, text(format!("task:{}", digest(&doc)?))))
}

struct Plan {
    models: Vec<Model>,
    model_id: String,
    manifest: Tree,
    run_digest: Blake3,
    seed: u64,
    first: u32,
    per: u32,
    workers: usize,
    floor: Option<Floor>,
    hold: Option<String>,
    ranges: Randomization,
    profile: &'static ProfileRow,
    /// The profile with the step of this batch.
    options: SceneOptions,
    h: Rational,
    ticks: u64,
    ledger: PathBuf,
    argv: Tree,
    bad_control: Option<usize>,
}

impl Plan {
    fn run_identity(&self) -> RunIdentity<'_> {
        RunIdentity {
            digest: self.run_digest,
            model_id: &self.model_id,
            seed: self.seed,
            stack: BUILT_UNDER,
        }
    }
}

fn command(
    args: &Tree,
    models: &[Model],
    per: u32,
    seed: u64,
    seconds: &str,
    profile: &str,
) -> Tree {
    let mut argv = vec![text("frob"), text("sim"), text("run")];
    if args.get("designs").is_some() {
        for m in models {
            argv.extend([text("--designs"), text(&m.name)]);
        }
        argv.extend([text("--worlds-per-design"), text(per)]);
    } else {
        argv.extend([text(&models[0].name), text("--worlds"), text(per)]);
    }
    argv.extend([
        text("--tier"),
        text("batch-cpu"),
        text("--seed"),
        text(seed),
        text("--seconds"),
        text(seconds),
        text("--contact-profile"),
        text(profile),
    ]);
    if let Some(world) = args.get("world_addr").and_then(Tree::as_int53) {
        argv.extend([text("--world-addr"), text(world)]);
    }
    for key in ["task", "scene", "hold", "controller"] {
        if let Some(value) = args.get(key).and_then(Tree::as_str) {
            argv.extend([text(format!("--{key}")), text(value)]);
        }
    }
    argv.push(text("--json"));
    Tree::Arr(argv)
}

fn plan(args: &Tree, root: &Path, ledger: &Path) -> Result<Plan, HandlerFault> {
    let string = |k| args.get(k).and_then(Tree::as_str);
    let names = match (
        string("design"),
        args.get("designs").and_then(Tree::as_array),
    ) {
        (Some(single), None) => vec![single],
        (None, Some(list)) if !list.is_empty() => list
            .iter()
            .map(|v| {
                v.as_str()
                    .ok_or_else(|| bad_input("designs", "non-string", DESIGNS))
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => {
            return Err(bad_input(
                "designs",
                "missing or conflicting",
                "one positional design or --designs",
            ));
        }
    };
    let field = if args.get("designs").is_some() {
        "worlds_per_design"
    } else {
        "worlds"
    };
    let count = args.get(field).and_then(Tree::as_int53).unwrap_or(1);
    let per = u32::try_from(count)
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| bad_input(field, &count.to_string(), "a positive u32 world count"))?;
    let addr = args.get("world_addr").and_then(Tree::as_int53).unwrap_or(0);
    let first =
        u32::try_from(addr).map_err(|_| bad_input("world_addr", &addr.to_string(), "a u32"))?;
    if args.get("world_addr").is_some() && (per != 1 || names.len() != 1) {
        return Err(bad_input(
            "world_addr",
            &addr.to_string(),
            "one world of one positional design",
        ));
    }
    let seed = string("seed").unwrap_or("0");
    let seed: u64 = seed
        .parse()
        .map_err(|_| bad_input("seed", seed, "a decimal u64 string"))?;
    let selected = scene::contact_profile(string("contact_profile"))?;
    let profile = &selected.profile;
    let workers = checked_batch_workers(args, !ledger.exists())
        .map_err(|r| super::refused("FROB-REF-761", RefusalFields::of(&r)))?;
    let floor = string("scene")
        .map(|scene| Floor::named(root, scene))
        .transpose()?;
    let hold = string("hold").map(str::to_owned);
    let auto = string("controller") == Some(AUTO);
    if auto && let Some(hold) = &hold {
        return Err(bad_input("hold", hold, scene::NO_HOLD));
    }
    let floor = floor.or(auto.then_some(Floor::Level(scene::FLOOR_FRICTION)));
    let (ranges, task_id) = read_task(root, string("task"))?;
    let mut ids = BTreeSet::new();
    let mut models = Vec::new();
    let mut descriptors = Vec::new();
    let initial = ranges
        .draw(WorldAddr::recorded(seed, first, 0))
        .map_err(unmapped)?;
    let bodies = names
        .iter()
        .map(|name| Model::read(root, name, floor.is_some()))
        .collect::<Result<Vec<_>, _>>()?;
    // One batch has one step, the shortest that the motors of any of its robots need.
    let mut longest_s = f64::INFINITY;
    for model in &bodies {
        longest_s = longest_s.min(model.body.longest_step_s()?);
    }
    let parts = step_parts(profile.step_s(), longest_s);
    let options = scene::cut(profile, parts)?;
    let seconds = string("seconds").unwrap_or("2");
    let h = options.profile.step;
    let ticks = steps_of(seconds, (u128::from(h.num()), u128::from(h.den())))
        .filter(|n| *n > 0)
        .ok_or_else(|| {
            bad_input(
                "seconds",
                seconds,
                &format!("whole {}/{} s steps", h.num(), h.den()),
            )
        })? as u64;
    let total = u64::from(per).saturating_mul(names.len() as u64);
    if total.saturating_mul(ticks) > INT53_MAX as u64 {
        return Err(bad_input(
            field,
            &total.to_string(),
            "a batch with at most int53 world steps",
        ));
    }
    for (name, mut model) in names.iter().zip(bodies) {
        if !ids.insert(model.id.clone()) {
            return Err(bad_input(
                "designs",
                name,
                "distinct robot contents and import formats",
            ));
        }
        if auto && let Some(floor) = &floor {
            model.baseline = Some(model.body.baseline(floor, profile, parts)?);
        }
        let prepared = model.load(floor.as_ref(), hold.as_deref(), initial, &options)?;
        model.priority = prepared.ground.map(|(_, _, priority)| priority);
        if prepared.scene.facts().links == 0 {
            return Err(bad_input("design", name, "a robot with a moving link"));
        }
        if prepared.scene.profile().digest() != options.profile.digest() {
            return Err(unmapped(
                "batch scene disagrees with the selected contact profile",
            ));
        }
        let mut descriptor = vec![
            ("design_id".to_owned(), text(&model.id)),
            ("catalog_g1".to_owned(), Tree::Bool(model.g1)),
        ];
        // Batches without a controller keep the identity they had before there were controllers.
        if let Some(baseline) = &model.baseline {
            let (id, course) = baseline.identity();
            let controller = object([("id", text(id)), ("course", text(course))]);
            descriptor.push(("controller".to_owned(), controller));
        }
        if let Some(cards) = &model.body.motors {
            descriptor.push(("motors".to_owned(), text(cards.digest())));
        }
        descriptors.push(Tree::Obj(descriptor));
        models.push(model);
    }
    let argv = command(args, &models, per, seed, seconds, &profile.name);
    let model_id = format!(
        "m:{}",
        digest(&Tree::Arr(ids.into_iter().map(text).collect()))?
    );
    // The debug-only invalid control is an input to the experiment, independent
    // of the three product defects. No non-finite JSON is ever parsed or emitted.
    #[cfg(feature = "planted")]
    let bad_control = std::env::var("FROB_BATCH_NONFINITE_AT")
        .ok()
        .map(|v| {
            v.parse::<usize>()
                .ok()
                .filter(|i| (*i as u64) < total)
                .ok_or_else(|| bad_input("FROB_BATCH_NONFINITE_AT", &v, "a slot in this batch"))
        })
        .transpose()?;
    #[cfg(not(feature = "planted"))]
    let bad_control: Option<usize> = None;
    // A planted failure must never replay a clean result (or vice versa).
    #[cfg(feature = "planted")]
    let mutation = frob_core::planted::active_spec().map_or(Tree::Null, text);
    #[cfg(not(feature = "planted"))]
    let mutation = Tree::Null;
    let mut manifest = object([
        ("schema", text("frob.cpu-batch/1")),
        ("tier", text("batch-cpu")),
        ("designs", Tree::Arr(descriptors)),
        ("model_id", text(&model_id)),
        ("task_id", task_id),
        ("foundation_pin", text(foundation_pin()?)),
        ("profile_name", text(&profile.name)),
        ("profile", text(profile.digest())),
        ("step", Tree::Arr(vec![num(h.num()), num(h.den())])),
        ("ticks", num(ticks)),
        ("hold", hold.as_ref().map_or(Tree::Null, text)),
        ("servo_full_effort_at", num(SERVO_FULL_EFFORT_AT)),
        ("servo_damping_time_s", num(SERVO_DAMPING_TIME_S)),
        (
            "floor",
            floor.as_ref().map_or(Tree::Null, |f| num(f.friction())),
        ),
        ("floor_priority", num(FLOOR_PRIORITY)),
        ("seed", text(seed)),
        ("first_world", num(first)),
        ("worlds_per_design", num(per)),
        ("episode", num(0)),
        ("randomization", settings(ranges)),
        ("nonfinite_test_slot", bad_control.map_or(Tree::Null, num)),
        ("mutation", mutation),
        ("stack", stack_identity_tree(&BUILT_UNDER)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    if let (Tree::Obj(members), Some(Floor::World(terrain))) = (&mut manifest, &floor) {
        members.push(("world".to_owned(), text(terrain.recipe())));
    }
    let run_digest = digest(&manifest)?;
    Ok(Plan {
        models,
        model_id,
        manifest,
        run_digest,
        seed,
        first,
        per,
        workers,
        floor,
        hold,
        ranges,
        profile: selected,
        options,
        h,
        ticks,
        ledger: ledger.to_path_buf(),
        argv,
        bad_control,
    })
}

pub(super) fn prepare(
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    if req.common.estimate_only {
        return Err(unavailable("estimate_only", "true", "false"));
    }
    let meter = ctx.meter();
    let plan = plan(&req.args, Path::new("."), meter.path())?;
    if let Some(replay) = peek_existing(req, &plan.ledger, &plan.run_identity())? {
        return Ok(Preflight::Replay(replay));
    }
    checked_batch_workers(&req.args, true)
        .map_err(|r| super::refused("FROB-REF-761", RefusalFields::of(&r)))?;
    Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
        finish(cx, req, &plan)
    })))
}

pub(in crate::handlers) fn host_load_one_minute() -> Option<f64> {
    #[cfg(target_os = "macos")]
    let raw = {
        let out = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "vm.loadavg"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8(out.stdout).ok()?
    };
    #[cfg(not(target_os = "macos"))]
    let raw = std::fs::read_to_string("/proc/loadavg").ok()?;
    raw.trim_start()
        .trim_start_matches('{')
        .split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
}

fn draws(plan: &Plan) -> Result<Vec<(WorldAddr, Draw)>, HandlerFault> {
    let count = plan.models.len() * plan.per as usize;
    (0..count)
        .map(|index| {
            let offset = (index % plan.per as usize) as u32;
            let address = WorldAddr::recorded(plan.seed, plan.first + offset, 0);
            let key = if frob_core::planted!(crate::planted::CATALOG, "nc-2872") {
                WorldAddr::recorded(plan.seed, u32::try_from(index).map_err(unmapped)?, 0)
            } else {
                address
            };
            Ok((address, plan.ranges.draw(key).map_err(unmapped)?))
        })
        .collect()
}

fn load_input(
    plan: &Plan,
    index: usize,
    (address, draw): (WorldAddr, Draw),
) -> Result<BatchInput<Control>, HandlerFault> {
    let model = &plan.models[index / plan.per as usize];
    let floor = plan.floor.as_ref();
    let mut prepared = model.load(floor, plan.hold.as_deref(), draw, &plan.options)?;
    let mut control = Control::new(
        &mut prepared.scene,
        prepared.control,
        model.baseline.as_ref(),
        plan.ticks as f64,
    )
    .map_err(|r| scene::fault("design", &r))?;
    if plan.bad_control == Some(index) {
        let first = match &mut control {
            Control::Constant(values) => values.first_mut(),
            Control::Auto(_) => None,
        };
        *first.ok_or_else(|| {
            bad_input(
                "FROB_BATCH_NONFINITE_AT",
                "no constant input",
                "a scene with an actuator and without a controller",
            )
        })? = f64::NAN;
    }
    Ok(BatchInput {
        design_id: model.id.clone(),
        address,
        scene: prepared.scene,
        control,
    })
}

fn world_answer(row: &BatchRow, draw: Draw, drive: Option<Tree>) -> Tree {
    let (status, bad_tick, reason, refusal) = match &row.status {
        BatchStatus::Completed => ("completed", Tree::Null, Tree::Null, Tree::Null),
        BatchStatus::Cancelled => ("cancelled", Tree::Null, Tree::Null, Tree::Null),
        BatchStatus::Quarantined { tick, error } => {
            ("quarantined", num(tick), text(&error.reason), Tree::Null)
        }
        BatchStatus::Refused { tick, error } => {
            let (observed, required, unit) = match error.kind {
                RefereeRefusalKind::ContactPair { refused } => (
                    refused.to_string(),
                    "0".to_owned(),
                    "pairs of shapes the engine cannot collide",
                ),
                _ => (
                    error.reason.clone(),
                    "a scene the referee can step".to_owned(),
                    "scene",
                ),
            };
            (
                "refused",
                num(tick),
                text(&error.reason),
                object([
                    ("code", text("FROB-REF-802")),
                    ("pointer", text("/design")),
                    ("observed", text(observed)),
                    ("required", text(required)),
                    ("unit", text(unit)),
                    (
                        "repair",
                        text("Use collision shapes the referee can step. Run frob sim run --help."),
                    ),
                ]),
            )
        }
    };
    let mut answer = object([
        ("design_id", text(&row.design_id)),
        ("seed", text(row.address.run_seed)),
        ("world", num(row.address.world)),
        ("episode", num(row.address.episode)),
        ("status", text(status)),
        ("first_bad_tick", bad_tick),
        ("reason", reason),
        ("refusal", refusal),
        ("steps", num(row.steps)),
        ("contacts", num(row.contacts)),
        (
            "first_floor_friction",
            row.first_floor_friction.map_or(Tree::Null, num),
        ),
        ("friction_scale", num(draw.friction_scale())),
        ("mass_scale", num(draw.mass_scale())),
        ("initial_digest", text(&row.initial_digest)),
        ("terminal_digest", text(&row.terminal_digest)),
        (
            "final_state_digest",
            if row.status == BatchStatus::Completed {
                text(&row.terminal_digest)
            } else {
                Tree::Null
            },
        ),
    ]);
    if let (Tree::Obj(members), Some(drive)) = (&mut answer, drive) {
        members.push(("drive".to_owned(), drive));
    }
    if let (Tree::Obj(members), Some(account)) = (&mut answer, &row.energy) {
        members.push(("motors".to_owned(), motors::summary(account)));
    }
    answer
}

fn chunk(index: usize, steps: u64, answer: &Tree) -> Result<Tree, HandlerFault> {
    Ok(object([
        ("index", num(index)),
        ("tick_range", Tree::Arr(vec![num(0), num(steps)])),
        ("state_digest", text(digest(answer)?)),
    ]))
}

/// A stored response cannot turn an incomplete population into a successful
/// replay or switch evidence tier by dropping the batch member.
pub(super) fn verify_replay(args: &Tree, result: &Tree) -> Result<(), HandlerFault> {
    let requested = args.get("tier").and_then(Tree::as_str) == Some("batch-cpu");
    let invalid =
        || unmapped("stored batch disagrees with the requested tier, population or world digests");
    if result.get("batch").is_some() != requested {
        return Err(invalid());
    }
    let Some(batch) = result.get("batch") else {
        return Ok(());
    };
    let profile = scene::contact_profile(args.get("contact_profile").and_then(Tree::as_str))?;
    let recorded = batch.get("contact_profile").ok_or_else(invalid)?;
    if recorded.get("name") != Some(&text(&profile.profile.name))
        || recorded.get("digest") != Some(&text(profile.profile.digest()))
    {
        return Err(invalid());
    }
    let rows = batch
        .get("rows")
        .and_then(Tree::as_array)
        .ok_or_else(invalid)?;
    let chunks = result.get("chunks").ok_or_else(invalid)?;
    let parts = chunks.as_array().ok_or_else(invalid)?;
    let models = args.get("designs").and_then(Tree::as_array);
    let key = if models.is_some() {
        "worlds_per_design"
    } else {
        "worlds"
    };
    let per = usize::try_from(args.get(key).and_then(Tree::as_int53).unwrap_or(1))
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(invalid)?;
    let first = usize::try_from(args.get("world_addr").and_then(Tree::as_int53).unwrap_or(0))
        .map_err(|_| invalid())?;
    let seed = args.get("seed").and_then(Tree::as_str).unwrap_or("0");
    let designs = batch
        .get("designs")
        .and_then(Tree::as_array)
        .ok_or_else(invalid)?;
    if designs.len() != models.map_or(1, <[Tree]>::len)
        || rows.is_empty()
        || Some(rows.len()) != per.checked_mul(designs.len())
        || rows.len() != parts.len()
        || batch.get("worlds_per_design") != Some(&num(per))
        || batch.get("population") != Some(&num(rows.len()))
        || result.get("final_state_digest") != Some(&text(digest(chunks)?))
    {
        return Err(invalid());
    }
    let auto = args.get("controller").and_then(Tree::as_str) == Some(AUTO);
    let mut fell = 0_usize;
    let states = ["completed", "quarantined", "refused", "cancelled"];
    let mut totals = [0_usize; 4];
    let mut steps = 0_u64;
    for (i, (row, part)) in rows.iter().zip(parts).enumerate() {
        let model = &designs[i / per];
        let name = models.map_or_else(|| args.get("design"), |names| names.get(i / per));
        if model.get("design") != name
            || model.get("design_id").is_none()
            || model.get("design_id") != row.get("design_id")
            || row.get("world") != Some(&num(first.checked_add(i % per).ok_or_else(invalid)?))
            || row.get("seed").and_then(Tree::as_str) != Some(seed)
            || row.get("episode") != Some(&num(0))
        {
            return Err(invalid());
        }
        let n = row
            .get("steps")
            .and_then(Tree::as_int53)
            .and_then(|v| u64::try_from(v).ok())
            .ok_or_else(invalid)?;
        let status = row
            .get("status")
            .and_then(Tree::as_str)
            .ok_or_else(invalid)?;
        let bucket = states
            .iter()
            .position(|s| *s == status)
            .ok_or_else(invalid)?;
        totals[bucket] += 1;
        let drive = row.get("drive").map(|d| d.get("fell"));
        if drive.is_some() != auto
            || model.get("controller").is_some() != auto
            || row.get("motors").is_some() != model.get("motors").is_some()
        {
            return Err(invalid());
        }
        fell += usize::from(drive == Some(Some(&Tree::Bool(true))));
        steps = steps.checked_add(n).ok_or_else(invalid)?;
        // Members come back from the store in canonical order.
        if !part.same_value(&chunk(i, n, row)?) {
            return Err(invalid());
        }
    }
    if result.get("steps") != Some(&num(steps))
        || states
            .iter()
            .zip(totals)
            .any(|(k, v)| batch.get(k) != Some(&num(v)))
        || batch.get("fell") != auto.then(|| num(fell)).as_ref()
    {
        return Err(invalid());
    }
    Ok(())
}

enum LoadStop {
    BudgetExpired,
    Fault,
}

fn finish(cx: &DispatchCx, req: &ResolvedRequest, plan: &Plan) -> Result<Envelope, HandlerFault> {
    finish_outcome(cx, finish_inner(cx, req, plan))
}

fn finish_inner(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    plan: &Plan,
) -> Result<Envelope, HandlerFault> {
    finish_with_guard(cx, req, plan, |_| {}, |i, draw| load_input(plan, i, draw))
}

fn finish_with_guard(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    plan: &Plan,
    before_load: impl Fn(usize) + Sync,
    load: impl Fn(usize, (WorldAddr, Draw)) -> Result<BatchInput<Control>, HandlerFault> + Sync,
) -> Result<Envelope, HandlerFault> {
    let run = plan.run_identity();
    let mut record = match begin(cx, req, &plan.ledger, &run)? {
        Begun::Replayed(answer) => return Ok(*answer),
        Begun::New(record) => record,
    };
    let trace = m0::new_trace(m0::unix_ms()).map_err(unmapped)?;
    if cx.admission_expired() {
        return record.budget_stop(cx, req, &run, trace, m0::unix_ms(), 0);
    }
    let load_avg = host_load_one_minute();
    let wall = Instant::now();
    let draws = draws(plan)?;
    let engine =
        RefereeBatch::new(draws.len(), plan.workers).map_err(|e| scene::fault("designs", &e))?;
    let stepped = AtomicU64::new(0);
    let first_fault: Mutex<Option<(usize, HandlerFault)>> = Mutex::new(None);
    let measured = match engine.run_with_progress(
        plan.h,
        plan.ticks,
        |i| {
            before_load(i);
            if cx.admission_expired() {
                return Err(LoadStop::BudgetExpired);
            }
            load(i, draws[i]).map_err(|fault| {
                let mut slot = first_fault
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if slot.as_ref().is_none_or(|(earlier, _)| i < *earlier) {
                    *slot = Some((i, fault));
                }
                LoadStop::Fault
            })
        },
        || cx.is_cancelled(),
        |world_steps| {
            if world_steps > 0 {
                stepped.fetch_add(world_steps, Ordering::Relaxed);
            }
        },
    ) {
        Ok(measured) => measured,
        Err(BatchError::Load(LoadStop::BudgetExpired | LoadStop::Fault)) => {
            let total_steps = stepped.load(Ordering::Relaxed);
            if let Some((_, fault)) = first_fault
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
            {
                record.record_failed_steps(total_steps)?;
                return Err(fault);
            }
            return record.budget_stop(cx, req, &run, trace, m0::unix_ms(), total_steps);
        }
        Err(BatchError::Referee(error)) => {
            record.record_failed_steps(stepped.load(Ordering::Relaxed))?;
            return Err(scene::fault("design", &error));
        }
    };
    if cx.admission_expired() {
        return record.budget_stop(
            cx,
            req,
            &run,
            trace,
            m0::unix_ms(),
            stepped.load(Ordering::Relaxed),
        );
    }
    let load = load_avg;
    let elapsed = wall.elapsed().as_secs_f64();
    let stepping = measured.stepping.as_secs_f64();
    let (rows, controls) = (measured.rows, measured.controls);
    if rows.len() != draws.len() || rows.is_empty() {
        return Err(unmapped(
            "batch returned a different population than it admitted",
        ));
    }
    let run_id = format!("r:{}", run.digest);
    let mut steps = 0_u64;
    let mut contacts = 0_u64;
    let mut completed = 0_usize;
    let mut quarantined = 0_usize;
    let mut refused = 0_usize;
    let mut cancelled = 0_usize;
    let mut fell = 0_usize;
    let mut answers = Vec::new();
    let mut episodes = Vec::new();
    let mut chunks = Vec::new();
    let driven = rows.iter().zip(&controls);
    for (i, ((row, control), (address, draw))) in driven.zip(draws).enumerate() {
        if row.address != address || row.design_id != plan.models[i / plan.per as usize].id {
            return Err(unmapped("batch reordered the requested design or address"));
        }
        steps += row.steps;
        contacts += row.contacts;
        match &row.status {
            BatchStatus::Completed => completed += 1,
            BatchStatus::Refused { .. } => refused += 1,
            BatchStatus::Quarantined { .. } => quarantined += 1,
            BatchStatus::Cancelled => cancelled += 1,
        }
        let drive = control.drive().map(|(drive, down)| {
            fell += usize::from(down);
            drive
        });
        let answer = world_answer(row, draw, drive);
        let key = format!(
            "{run_id}/{}/{}/{}",
            row.design_id, row.address.world, row.address.episode
        );
        let mut episode = object([
            ("run_id", text(&run_id)),
            ("model_id", text(&row.design_id)),
            ("world", num(row.address.world)),
            ("episode", num(row.address.episode)),
            ("seed", text(row.address.run_seed)),
            ("stack", stack_identity_tree(&run.stack)),
            ("result", answer.clone()),
        ]);
        // The answer has the short form of it.
        if let (Tree::Obj(members), Some(account)) = (&mut episode, &row.energy) {
            members.push(("motors".to_owned(), motors::tree(account, true)));
        }
        episodes.push((key, episode.to_canonical().map_err(unmapped)?));
        // One chunk per addressed world. Include the terminal status in the
        // comparison digest so a missing solve cannot reproduce a success.
        chunks.push(chunk(i, row.steps, &answer)?);
        answers.push(answer);
    }
    let population = if frob_core::planted!(crate::planted::CATALOG, "nc-2873") {
        rows.len() - quarantined
    } else {
        rows.len()
    };
    let mut findings = Vec::new();
    for (code, n) in [
        ("world-quarantined", quarantined),
        ("world-refused", refused),
        ("cancelled", cancelled),
    ] {
        if n > 0 {
            findings.push(object([("code", text(code)), ("count", num(n))]));
        }
    }
    let (n, d) = reduced(
        u128::from(steps) * u128::from(plan.h.num()),
        u128::from(plan.h.den()),
    )
    .unwrap_or((0, 1));
    let final_digest = digest(&Tree::Arr(chunks.clone()))?.to_hex();
    let profile = plan.profile;
    let (failing_laws, defects) = profile.known_at(plan.h);
    let designs = plan
        .models
        .iter()
        .map(|m| {
            let mut design = vec![
                ("design".to_owned(), text(&m.name)),
                ("design_id".to_owned(), text(&m.id)),
            ];
            if let Some(baseline) = &m.baseline {
                design.push(("controller".to_owned(), baseline.describe()));
            }
            if let Some(cards) = &m.body.motors {
                let motors = Tree::Obj(motors::described(cards));
                design.push(("motors".to_owned(), motors));
            }
            if let (Some(Floor::World(_)), Some(note)) =
                (&plan.floor, m.priority.and_then(scene::raised))
            {
                design.push(("priority_raised".to_owned(), text(note)));
            }
            Tree::Obj(design)
        })
        .collect();
    let rate = (stepping > 0.0).then(|| num(steps as f64 / stepping));
    let mut batch = object([
        ("designs", Tree::Arr(designs)),
        ("population", num(population)),
        ("completed", num(completed)),
        ("quarantined", num(quarantined)),
        ("refused", num(refused)),
        ("cancelled", num(cancelled)),
        ("worlds_per_design", num(plan.per)),
        (
            "step_s",
            Tree::Arr(vec![num(plan.h.num()), num(plan.h.den())]),
        ),
        ("ticks_per_world", num(plan.ticks)),
        ("workers", num(plan.workers)),
        ("contacts", num(contacts)),
        ("wall_s", num(elapsed)),
        ("loading_wall_s", num(measured.loading.as_secs_f64())),
        ("stepping_wall_s", num(stepping)),
        ("world_steps_per_second", rate.unwrap_or(Tree::Null)),
        ("load_average_1m", load.map_or(Tree::Null, num)),
        ("randomization", settings(plan.ranges)),
        (
            "contact_profile",
            object([
                ("name", text(&profile.profile.name)),
                ("digest", text(profile.profile.digest())),
                ("failing_laws", scene::strings(failing_laws)),
                ("defects", scene::strings(&defects)),
            ]),
        ),
        ("rows", Tree::Arr(answers)),
    ]);
    if let Tree::Obj(members) = &mut batch {
        if plan.models.iter().any(|m| m.baseline.is_some()) {
            members.push(("fell".to_owned(), num(fell)));
        }
        if let Some(Floor::World(terrain)) = &plan.floor {
            members.push(("world".to_owned(), Tree::Obj(terrain.describe())));
        }
    }
    let produced = Produced {
        source: None,
        trace,
        end_ms: m0::unix_ms(),
        steps: steps as i64,
        cancelled: cancelled > 0,
        sim_seconds: Tree::Arr(vec![num(n), num(d)]),
        chunks,
        final_digest: &final_digest,
        observables: object([("population", num(population)), ("contacts", num(contacts))]),
        findings,
    };
    let run_row = |state: &str| {
        object([
            ("run_id", text(&run_id)),
            ("manifest_hash", text(run.digest)),
            ("manifest", plan.manifest.clone()),
            ("stack", stack_identity_tree(&run.stack)),
            ("state", text(state)),
        ])
        .to_canonical()
    };
    record.commit_with_rows(cx, req, &run, produced, &episodes, run_row, |recorded| {
        object([
            ("run", text(&run_id)),
            ("trace", text(trace)),
            ("final_state_digest", text(&final_digest)),
            ("chunks", recorded.chunks),
            ("steps", num(steps)),
            ("sim_seconds", recorded.sim_seconds),
            ("oracle_match", text("no-fixture")),
            ("rollout_match", text("no-fixture")),
            (
                "outcome",
                text(if cancelled > 0 {
                    "cancelled"
                } else {
                    "completed"
                }),
            ),
            ("reproduced", Tree::Bool(recorded.reproduced)),
            ("recorded_command", plan.argv.clone()),
            ("execution_authorized", Tree::Bool(false)),
            ("hardware_safety_signoff", Tree::Bool(false)),
            ("sim_to_real_certified", Tree::Bool(false)),
            ("batch", batch),
            ("findings", recorded.findings),
        ])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TASK: &str = r#"{
      "schema":"frob.task/1","execution_authorized":false,
      "hardware_safety_signoff":false,"sim_to_real_certified":false,
      "randomization":{"mass_scale":[1,1],"friction_scale":[0.25,0.75]}
    }"#;

    #[test]
    fn batch_binds_the_opened_design_and_preserves_its_draw_across_a_file_edit() {
        use std::fs;
        let trace = m0::new_trace(m0::unix_ms()).unwrap();
        let root = std::env::temp_dir().join(format!("frob-batch-document-{trace}"));
        fs::create_dir(&root).unwrap();
        let save = |name: &str, bytes: &[u8]| fs::write(root.join(name), bytes).unwrap();
        let (xml, _) = SceneRobot::Quadruped12.file();
        save("quad.mjcf", xml.as_bytes());
        let doc = crate::handlers::design::open(&root, "quad.mjcf", "design")
            .unwrap()
            .design;
        let edited = doc.edited(&[("control_period", "15ms")]).unwrap().0;
        assert_ne!(doc.id().unwrap(), edited.id().unwrap());
        assert_eq!(doc.source(), edited.source());
        save("quad.fbot", doc.canonical_bytes().unwrap().as_bytes());
        let args = Tree::parse(br#"{"tier":"batch-cpu","design":"quad.fbot","worlds":2,"seed":"1","seconds":"0.02","scene":"flat:0.5","workers":1}"#).unwrap();
        let ledger = root.join("test.db");
        let first = plan(&args, &root, &ledger).unwrap();
        let original = Model::read(&root, "quad.mjcf", true).unwrap();
        assert_eq!(first.models[0].id, original.id);
        save("quad.fbot", edited.canonical_bytes().unwrap().as_bytes());
        let next = plan(&args, &root, &ledger).unwrap();
        assert_ne!(first.model_id, next.model_id);
        assert_ne!(first.run_digest, next.run_digest);
        let draws = draws(&first).unwrap();
        let rows = RefereeBatch::new(draws.len(), first.workers)
            .unwrap()
            .run(
                first.h,
                first.ticks,
                |i| load_input(&first, i, draws[i]),
                || false,
            )
            .unwrap()
            .rows;
        assert_eq!(rows.len(), 2);
        for (row, (_, draw)) in rows.iter().zip(draws) {
            assert_eq!(row.design_id, original.id);
            let mut solo = original
                .load(first.floor.as_ref(), None, draw, &first.options)
                .unwrap();
            assert_eq!(row.initial_digest, solo.scene.state_digest());
            for _ in 0..first.ticks {
                solo.scene.step(&solo.control, first.h).unwrap();
            }
            assert_eq!(row.status, BatchStatus::Completed);
            assert_eq!(row.terminal_digest, solo.scene.state_digest());
        }
    }

    #[test]
    fn a_batch_of_a_robot_file_over_the_limit_names_both_numbers() {
        let trace = m0::new_trace(m0::unix_ms()).unwrap();
        let root = std::env::temp_dir().join(format!("frob-batch-limit-{trace}"));
        std::fs::create_dir(&root).unwrap();
        // The world and the robot count too, so 65,535 others are one body too many.
        let robot = r#"<body name="r" pos="0 0 1"><freejoint/><geom size="1"/></body>"#;
        let others = r#"<body mocap="true"><geom size="1"/></body>"#.repeat(65_535);
        let xml = format!("<mujoco><worldbody>{robot}{others}</worldbody></mujoco>");
        std::fs::write(root.join("crowd.xml"), xml).unwrap();
        let args = Tree::parse(
            br#"{"tier":"batch-cpu","design":"crowd.xml","worlds":2,"seed":"1","seconds":"0.02","scene":"flat:0.5","workers":1}"#,
        )
        .unwrap();
        let refused = plan(&args, &root, &root.join("test.db")).err().unwrap();
        let HandlerFault::Refused { code, fields } = refused else {
            panic!("not a refusal")
        };
        assert_eq!((&*code, &*fields.pointer), ("FROB-REF-802", "/design"));
        assert_eq!(
            (&*fields.observed, &*fields.required, &*fields.unit),
            ("65537", "at most 65536", "bodies")
        );
    }

    #[test]
    fn one_controller_drives_its_design_in_every_world_whoever_steps_it() {
        use frob_design::{Design, Family};
        use std::fs;
        let trace = m0::new_trace(m0::unix_ms()).unwrap();
        let root = std::env::temp_dir().join(format!("frob-batch-auto-{trace}"));
        fs::create_dir(&root).unwrap();
        let design = Design::new(Family::Balancer).unwrap();
        fs::write(
            root.join("two.fbot"),
            design.canonical_bytes().unwrap().as_bytes(),
        )
        .unwrap();
        let task = TASK
            .replace("[1,1]", "[0.8,1.2]")
            .replace("[0.25,0.75]", "[0.5,1]")
            .replace(
                r#""randomization":{"#,
                r#""randomization":{"velocity_delta":[-0.05,0.05],"#,
            );
        fs::write(root.join("draws.ftask"), task).unwrap();
        let args = |more: &str| {
            let text = format!(
                r#"{{"tier":"batch-cpu","design":"two.fbot","worlds":3,"seed":"7","seconds":"1","controller":"auto","task":"draws.ftask"{more}}}"#
            );
            Tree::parse(text.as_bytes()).unwrap()
        };
        let ledger = root.join("test.db");
        let ran = |workers: usize| {
            let plan = plan(&args(&format!(r#","workers":{workers}"#)), &root, &ledger).unwrap();
            assert_eq!(plan.floor, Some(Floor::Level(scene::FLOOR_FRICTION)));
            let draws = draws(&plan).unwrap();
            let run = RefereeBatch::new(draws.len(), plan.workers)
                .unwrap()
                .run(
                    plan.h,
                    plan.ticks,
                    |i| load_input(&plan, i, draws[i]),
                    || false,
                )
                .unwrap();
            let drives = run.controls.iter().map(|c| c.drive().unwrap());
            let answers: Vec<_> = run
                .rows
                .iter()
                .zip(draws.iter())
                .zip(drives)
                .map(|((row, (_, draw)), (drive, fell))| {
                    assert_eq!(row.status, BatchStatus::Completed);
                    assert!(!fell, "world {} fell: {drive:?}", row.address.world);
                    world_answer(row, *draw, Some(drive))
                })
                .collect();
            (plan.run_digest, answers)
        };
        let (one, three) = (ran(1), ran(3));
        assert_eq!(one, three);
        let mut ends: Vec<_> = one.1.iter().map(|a| a.get("terminal_digest")).collect();
        ends.dedup();
        assert_eq!(ends.len(), 3, "every world has a robot of its own");

        let hold = plan(&args(r#","hold":"home""#), &root, &ledger);
        assert!(
            matches!(hold, Err(HandlerFault::Refused { fields, .. }) if fields.pointer == "/hold")
        );
    }

    #[test]
    fn every_world_of_a_batch_keeps_the_whole_account_of_its_motors() {
        use super::scene::tests::{refusal, resolved, result};
        use crate::envelope::Schema;
        use crate::handlers::telemetry::energy::energy_at;
        use crate::registry::lookup_schema;
        use frob_design::{Design, Family};
        use std::fs;
        let trace = m0::new_trace(m0::unix_ms()).unwrap();
        let root = std::env::temp_dir().join(format!("frob-batch-energy-{trace}"));
        fs::create_dir(&root).unwrap();
        let cart = [
            ("rear_left", "driven"),
            ("rear_right", "driven"),
            ("motor_card", "hub-motor"),
            ("battery", "li-ion-24v"),
        ];
        let cart = Design::new(Family::Cart).unwrap().edited(&cart).unwrap().0;
        fs::write(
            root.join("cart.fbot"),
            cart.canonical_bytes().unwrap().as_bytes(),
        )
        .unwrap();
        let args = r#"{"tier":"batch-cpu","design":"cart.fbot","worlds":2,"seed":"3","seconds":"0.3","controller":"auto"}"#;
        let request = resolved(Tree::parse(args.as_bytes()).unwrap(), None);
        let ledger = root.join("test.db");
        let plan = plan(&request.args, &root, &ledger).unwrap();
        assert_eq!((plan.h, plan.ticks), (Rational::new(1, 2000).unwrap(), 600));
        let answer = finish(&DispatchCx::new(), &request, &plan).unwrap();
        let schema = |name| {
            let schema = lookup_schema(name).unwrap();
            Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap()
        };
        schema("frob.sim.run.out/1")
            .validate(result(&answer))
            .unwrap();
        let ask = |more: &[(&str, Tree)]| {
            let mut args = vec![("run", result(&answer).get("run").unwrap().clone())];
            args.extend(more.iter().cloned());
            let args = args.into_iter().map(|(k, v)| (k.to_owned(), v));
            energy_at(&Tree::Obj(args.collect()), &ledger)
        };
        let batch = result(&answer).get("batch").unwrap();
        let rows = batch.get("rows").and_then(Tree::as_array).unwrap();
        let accounts = rows.iter().enumerate().map(|(world, row)| {
            let answer = ask(&[("world", num(world))]).unwrap();
            let told = result(&answer);
            schema("frob.telemetry.energy.out/1")
                .validate(told)
                .unwrap();
            let account = told.get("account").unwrap().clone();
            // The row of the answer has the short form of the same account.
            let Some(Tree::Obj(short)) = row.get("motors") else {
                panic!("world {world} says nothing of its motors: {row:?}");
            };
            for (name, value) in short {
                assert_eq!(account.get(name), Some(value), "world {world}: {name}");
            }
            let joints = account.get("joints").and_then(Tree::as_array).unwrap();
            assert_eq!(joints.len(), 4);
            let copper = |joint: &Tree| joint.get("copper_j").and_then(Tree::as_f64);
            assert!(joints.iter().all(|joint| copper(joint) > Some(0.)));
            account
        });
        let accounts: Vec<_> = accounts.collect();
        assert_ne!(accounts[0], accounts[1], "each world has its own draw");
        for (more, pointer) in [
            (vec![], "/world"),
            (vec![("world", num(2))], "/world"),
            (vec![("world", num(0)), ("design", text("d:0"))], "/design"),
        ] {
            assert_eq!(refusal(ask(&more)).1, pointer);
        }
    }

    #[test]
    fn every_drawn_world_scales_the_friction_of_the_same_terrain() {
        use frob_scene::terrain::{Family, World};
        use std::fs;
        let trace = m0::new_trace(m0::unix_ms()).unwrap();
        let root = std::env::temp_dir().join(format!("frob-batch-world-{trace}"));
        fs::create_dir(&root).unwrap();
        let slider = include_str!("../../../tests/fixtures/slider.xml");
        fs::write(root.join("slider.xml"), slider).unwrap();
        fs::write(root.join("draws.ftask"), TASK).unwrap();
        let save = |height| {
            let set = [("height", height)];
            let world = World::new(Family::Rubble, 5, &set, &[]).unwrap();
            let bytes = world.canonical_bytes().unwrap();
            fs::write(root.join("rubble.fscene"), bytes.as_bytes()).unwrap();
        };
        save("40mm");
        let args = Tree::parse(br#"{"tier":"batch-cpu","design":"slider.xml","worlds":3,"seed":"1","seconds":"0.1","scene":"rubble.fscene","task":"draws.ftask","workers":2}"#).unwrap();
        let ledger = root.join("test.db");
        let planned = plan(&args, &root, &ledger).unwrap();
        save("41mm");
        let higher = plan(&args, &root, &ledger).unwrap();
        assert_ne!(planned.run_digest, higher.run_digest);
        let draws = draws(&planned).unwrap();
        let rows = RefereeBatch::new(draws.len(), planned.workers)
            .unwrap()
            .run(
                planned.h,
                planned.ticks,
                |i| load_input(&planned, i, draws[i]),
                || false,
            )
            .unwrap()
            .rows;
        for (row, (_, draw)) in rows.iter().zip(draws) {
            assert_eq!(row.status, BatchStatus::Completed);
            let friction = row
                .first_floor_friction
                .expect("the box lies on the ground");
            assert!((friction - 0.8 * draw.friction_scale()).abs() < 1e-12);
            let mut solo = planned.models[0]
                .load(planned.floor.as_ref(), None, draw, &planned.options)
                .unwrap();
            for _ in 0..planned.ticks {
                solo.scene.step(&solo.control, planned.h).unwrap();
            }
            assert_eq!(row.terminal_digest, solo.scene.state_digest());
        }
    }

    #[test]
    fn batch_replay_refuses_changed_tier_denominator_status_or_digest() {
        let args = object([
            ("tier", text("batch-cpu")),
            ("workers", num(4)),
            ("design", text("g1")),
            ("world_addr", num(9)),
        ]);
        let model = object([("design", text("g1")), ("design_id", text("m:example"))]);
        let answer = object([
            ("steps", num(3)),
            ("status", text("completed")),
            ("world", num(9)),
            ("seed", text("0")),
            ("episode", num(0)),
            ("design_id", text("m:example")),
        ]);
        let chunks = Tree::Arr(vec![chunk(0, 3, &answer).unwrap()]);
        let profile = &scene::contact_profile(None).unwrap().profile;
        let result = object([
            ("steps", num(3)),
            ("final_state_digest", text(digest(&chunks).unwrap())),
            ("chunks", chunks),
            (
                "batch",
                object([
                    (
                        "contact_profile",
                        object([
                            ("name", text(&profile.name)),
                            ("digest", text(profile.digest())),
                        ]),
                    ),
                    ("designs", Tree::Arr(vec![model])),
                    ("worlds_per_design", num(1)),
                    ("rows", Tree::Arr(vec![answer])),
                    ("population", num(1)),
                    ("completed", num(1)),
                    ("quarantined", num(0)),
                    ("refused", num(0)),
                    ("cancelled", num(0)),
                ]),
            ),
        ]);
        let stored = result.to_canonical().unwrap();
        let roundtrip = Tree::parse(stored.as_bytes()).unwrap();
        verify_replay(&args, &roundtrip).unwrap();
        let solo = object([("tier", text("referee"))]);
        assert!(verify_replay(&solo, &roundtrip).is_err());
        assert!(verify_replay(&args, &Tree::Null).is_err());
        let altered = stored.as_str().replace(&profile.digest(), "wrong-profile");
        assert_ne!(altered, stored.as_str());
        assert!(verify_replay(&args, &Tree::parse(altered.as_bytes()).unwrap()).is_err());
        for (old, new) in [
            (r#""population":1"#, r#""population":0"#),
            (r#""completed":1"#, r#""completed":0"#),
            (r#""world":9"#, r#""world":8"#),
            (r#""status":"completed""#, r#""status":"refused""#),
            (r#""tick_range":[0,3]"#, r#""tick_range":[1,3]"#),
        ] {
            let bad = stored.as_str().replace(old, new);
            assert_ne!(bad, stored.as_str());
            assert!(verify_replay(&args, &Tree::parse(bad.as_bytes()).unwrap()).is_err());
        }
    }

    #[test]
    fn batch_task_binds_the_canonical_document_and_defaults_only_missing_ranges() {
        let (ranges, id) = parse_task("a.ftask", TASK.as_bytes()).unwrap();
        assert_eq!(
            ranges,
            Randomization {
                mass_scale: [1.0; 2],
                friction_scale: [0.25, 0.75],
                velocity_delta: Randomization::default().velocity_delta,
            }
        );
        let same = TASK.replace([' ', '\n'], "");
        assert_eq!(
            parse_task("b.ftask", same.as_bytes()).unwrap(),
            (ranges, id.clone())
        );
        let other = TASK.replace("0.25", "0.5");
        assert_ne!(parse_task("a.ftask", other.as_bytes()).unwrap().1, id);
        assert_eq!(
            read_task(Path::new("."), None).unwrap(),
            (Randomization::default(), Tree::Null)
        );
    }

    #[test]
    fn batch_task_refuses_bad_ranges_authority_and_unimplemented_task_fields() {
        for bad in [
            TASK.replace("[1,1]", "[2,1]"),
            TASK.replace("[1,1]", "[0,1]"),
            TASK.replace("[1,1]", "[1]"),
            TASK.replace("[1,1]", r#"["one",1]"#),
            TASK.replace("friction_scale", "friction_sacle"),
            TASK.replace("frob.task/1", "frob.task/2"),
            TASK.replace(r#""execution_authorized":false,"#, ""),
            TASK.replace("false", "true"),
            TASK.replace(r#""randomization":"#, r#""score":0,"randomization":"#),
        ] {
            assert!(
                matches!(
                    parse_task("bad.ftask", bad.as_bytes()),
                    Err(HandlerFault::Refused { code, .. }) if code == "FROB-REF-802"
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn batch_admission_expiry_stops_loading_and_preserves_earlier_load_fault_and_steps() {
        use std::sync::{Arc, Condvar};
        use std::time::Duration;

        use frob_chronicle::m0::TableId;

        use crate::dispatch::{AdmissionControl, CommonArgs, InputSchema, Pipeline, Request};
        use crate::envelope::{Cost, FaultContext, Outcome, embedded_registry};
        use crate::envelope_meter::{Meter, local};
        use crate::registry::{lookup, lookup_schema};

        fn resolve(body: &str, key: &str) -> ResolvedRequest {
            let entry = lookup("sim.run").unwrap();
            let refusals = embedded_registry().unwrap();
            let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
            let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
            let schema = InputSchema::compile_for(entry, &merged, refusals).unwrap();
            let pipeline = Pipeline::new(
                vec![*entry],
                [("sim.run".to_owned(), schema)].into(),
                refusals.clone(),
            );
            let mut req = Request::new("sim.run", Tree::parse(body.as_bytes()).unwrap())
                .with_common(CommonArgs {
                    idempotency_key: Some(key.to_owned()),
                    ..Default::default()
                });
            req.envelope_token = None;
            pipeline.prepare(&req).unwrap().unwrap()
        }

        fn store() -> PathBuf {
            let trace = m0::new_trace(m0::unix_ms()).unwrap();
            std::env::temp_dir()
                .join(format!("frob-batch-expiry-{trace}"))
                .join("ledger.db")
        }

        type BatchLoader<'a> = dyn Fn(
                &Plan,
                &AdmissionControl,
                usize,
                (WorldAddr, Draw),
            ) -> Result<BatchInput<Control>, HandlerFault>
            + Sync
            + 'a;

        fn run_metered_guarded(
            path: &Path,
            body: &str,
            key: &str,
            setup: &dyn Fn(&DispatchCx, &AdmissionControl),
            before_load: &(dyn Fn(&AdmissionControl, usize) + Sync),
            loader: &BatchLoader<'_>,
        ) -> (Blake3, Envelope) {
            let resolved = resolve(body, key);
            let plan = plan(&resolved.args, Path::new("."), path).unwrap();
            let run = local::start(&resolved, None, None, None, Some(path)).unwrap();
            let control = Arc::clone(&run.control);
            let cx = DispatchCx::new().with_admission(Arc::clone(&control));
            setup(&cx, &control);
            let refusals = embedded_registry().unwrap();
            let env = match finish_outcome(
                &cx,
                finish_with_guard(
                    &cx,
                    &resolved,
                    &plan,
                    |i| before_load(&control, i),
                    |i, d| loader(&plan, &control, i, d),
                ),
            ) {
                Ok(env) => env,
                Err(HandlerFault::Refused { code, fields }) => {
                    Envelope::from_code_in(refusals, "sim.run", &code, fields, Cost::ZERO).unwrap()
                }
                Err(HandlerFault::Unmapped(_)) => Envelope::internal_fault(
                    &FaultContext {
                        verb: "sim.run".to_owned(),
                        idempotency_key: Some(key.to_owned()),
                        diagnostic_path: String::new(),
                    },
                    Cost::ZERO,
                ),
            };
            let env = run.finish(&cx, env).unwrap();
            (plan.run_identity().digest, env)
        }

        fn run_metered(
            path: &Path,
            body: &str,
            key: &str,
            setup: &dyn Fn(&DispatchCx, &AdmissionControl),
            loader: &BatchLoader<'_>,
        ) -> (Blake3, Envelope) {
            run_metered_guarded(path, body, key, setup, &|_, _| {}, loader)
        }

        let stepped_of = |path: &Path| {
            Meter::at(path)
                .snapshot()
                .unwrap()
                .get("worlds_stepped")
                .and_then(Tree::as_int53)
                .unwrap()
        };

        let meter_outcome = |path: &Path, env: &Envelope| {
            let wire = Tree::parse(env.to_canonical().unwrap().as_bytes()).unwrap();
            let token = wire
                .get("delta")
                .and_then(|d| d.get("envelope_meter"))
                .and_then(|m| m.get("token"))
                .and_then(Tree::as_str)
                .unwrap()
                .to_owned();
            Meter::at(path)
                .row(&token)
                .unwrap()
                .unwrap()
                .get("outcome")
                .and_then(Tree::as_str)
                .unwrap()
                .to_owned()
        };

        // 1. Mid-batch admission expiry (workers=1, worlds=4, ticks=10): world 0 completes (10),
        //    world 1 stops on tick 4 (3), worlds 2 & 3 are never loaded, worlds_stepped == 13.
        {
            let path = store();
            let body = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":4,"seconds":"0.02","seed":"101","workers":1}"#;
            let loaded = Mutex::new(Vec::new());
            let (digest, env) = run_metered(
                &path,
                body,
                "exp-stop-load",
                &|_, control| control.set_expire_after_cancel_polls(14),
                &|plan, _, i, d| {
                    loaded.lock().unwrap().push(i);
                    load_input(plan, i, d)
                },
            );
            assert_eq!(env.exit().code(), 4);
            assert_eq!(env.refusal().map(|r| r.code.as_str()), Some("FROB-REF-702"));
            assert_eq!(meter_outcome(&path, &env), "timed-out");
            assert_eq!(*loaded.lock().unwrap(), vec![0, 1]);
            assert_eq!(stepped_of(&path), 13);
            let ledger = m0::open(&path).unwrap();
            let run_id = format!("r:{digest}");
            assert!(
                ledger
                    .get_committed(
                        TableId::Meta,
                        m0::request_key("local", "exp-stop-load")
                            .unwrap()
                            .as_bytes()
                    )
                    .unwrap()
                    .is_none()
            );
            assert!(
                ledger
                    .get_committed(TableId::Run, run_id.as_bytes())
                    .unwrap()
                    .is_none()
            );
            assert!(
                ledger
                    .get_committed(TableId::Episode, m0::episode_key(&run_id).as_bytes())
                    .unwrap()
                    .is_none()
            );
        }

        // 2. Real load fault at world 1 after world 0 completed 10 steps, followed immediately
        //    by admission deadline expiry: preserves FROB-REF-802 (never 702), accounts exact
        //    10 steps, never loads world 2, leaves no Meta/Run/Episode rows.
        {
            let path = store();
            let body = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":3,"seconds":"0.02","seed":"101","workers":1}"#;
            let loaded = Mutex::new(Vec::new());
            let (digest, env) = run_metered(
                &path,
                body,
                "fault-then-deadline",
                &|_, _| {},
                &|plan, control, i, d| {
                    loaded.lock().unwrap().push(i);
                    if i == 1 {
                        control.expire_now();
                        return Err(bad_input("design", "world-1-fault", "a valid scene"));
                    }
                    load_input(plan, i, d)
                },
            );
            assert_eq!(env.exit().code(), 3);
            assert_eq!(env.refusal().map(|r| r.code.as_str()), Some("FROB-REF-802"));
            assert_eq!(meter_outcome(&path, &env), "failed");
            assert_eq!(*loaded.lock().unwrap(), vec![0, 1]);
            assert_eq!(stepped_of(&path), 10);
            let ledger = m0::open(&path).unwrap();
            let run_id = format!("r:{digest}");
            assert!(
                ledger
                    .get_committed(TableId::Run, run_id.as_bytes())
                    .unwrap()
                    .is_none()
            );
            assert!(
                ledger
                    .get_committed(
                        TableId::Meta,
                        m0::request_key("local", "fault-then-deadline")
                            .unwrap()
                            .as_bytes()
                    )
                    .unwrap()
                    .is_none()
            );
        }

        // 3. Multi-worker (workers=2, worlds=4): real load fault at world 1 beats later
        //    admission expiry on worlds 2..3, preserves FROB-REF-802, never loads worlds 2..3.
        //    Uses one Mutex of phase flags with bounded Condvar::wait_timeout_while so a
        //    load_input error or spawn failure wakes the peer immediately instead of deadlocking.
        {
            #[derive(Default)]
            struct Phase {
                world0_loaded: bool,
                world1_entered: bool,
                world1_expired: bool,
                aborted: bool,
            }
            const WAIT_LIMIT: Duration = Duration::from_secs(5);
            let phase = (Mutex::new(Phase::default()), Condvar::new());
            let abort_phase = || {
                let (lock, cvar) = &phase;
                lock.lock().unwrap().aborted = true;
                cvar.notify_all();
            };
            let wait_for = |label: &'static str, pred: fn(&Phase) -> bool| -> Result<(), String> {
                let (lock, cvar) = &phase;
                let guard = lock.lock().unwrap();
                let (guard, timeout) = cvar
                    .wait_timeout_while(guard, WAIT_LIMIT, |p| !pred(p) && !p.aborted)
                    .unwrap();
                if pred(&guard) {
                    Ok(())
                } else {
                    Err(format!(
                        "bounded handshake `{label}` failed (timed_out={}, aborted={}, world0_loaded={}, world1_entered={}, world1_expired={})",
                        timeout.timed_out(),
                        guard.aborted,
                        guard.world0_loaded,
                        guard.world1_entered,
                        guard.world1_expired,
                    ))
                }
            };

            let path = store();
            let body = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":4,"seconds":"0.02","seed":"101","workers":2}"#;
            let loaded = Mutex::new(Vec::new());
            let handshake_err = Mutex::new(None::<String>);
            let (_, env) = run_metered(
                &path,
                body,
                "mw-fault-over-deadline",
                &|_, _| {},
                &|plan, control, i, d| {
                    loaded.lock().unwrap().push(i);
                    if i == 0 {
                        let input = match load_input(plan, i, d) {
                            Ok(input) => input,
                            Err(err) => {
                                abort_phase();
                                return Err(err);
                            }
                        };
                        {
                            let (lock, cvar) = &phase;
                            lock.lock().unwrap().world0_loaded = true;
                            cvar.notify_all();
                        }
                        if let Err(msg) = wait_for("world-0-wait-world-1-expired", |p| {
                            p.world1_entered && p.world1_expired
                        }) {
                            abort_phase();
                            *handshake_err.lock().unwrap() = Some(msg);
                            return Err(unmapped("world-0 handshake timeout"));
                        }
                        return Ok(input);
                    }
                    if i == 1 {
                        {
                            let (lock, cvar) = &phase;
                            lock.lock().unwrap().world1_entered = true;
                            cvar.notify_all();
                        }
                        if let Err(msg) =
                            wait_for("world-1-wait-world-0-loaded", |p| p.world0_loaded)
                        {
                            abort_phase();
                            *handshake_err.lock().unwrap() = Some(msg);
                            return Err(unmapped("world-1 handshake timeout"));
                        }
                        control.expire_now();
                        {
                            let (lock, cvar) = &phase;
                            lock.lock().unwrap().world1_expired = true;
                            cvar.notify_all();
                        }
                        return Err(bad_input(
                            "design",
                            "earlier-world-1-fault",
                            "a valid scene",
                        ));
                    }
                    load_input(plan, i, d)
                },
            );
            if let Some(msg) = handshake_err.lock().unwrap().take() {
                panic!("concurrent handshake failed: {msg}");
            }
            assert_eq!(env.exit().code(), 3);
            assert_eq!(env.refusal().map(|r| r.code.as_str()), Some("FROB-REF-802"));
            assert_eq!(meter_outcome(&path, &env), "failed");
            let seen = loaded.lock().unwrap();
            assert!(!seen.contains(&2));
            assert!(!seen.contains(&3));
            assert_eq!(stepped_of(&path), 0);
        }

        // 4. Ordinary caller cancellation (!admission_expired): loads all 3 worlds and
        //    preserves canonical address order, initial_digest == terminal_digest, and replay.
        {
            let path = store();
            let body = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":3,"seconds":"0.02","seed":"101","workers":2}"#;
            let loaded = Mutex::new(Vec::new());
            let (_, env) = run_metered(
                &path,
                body,
                "caller-cancel-digests",
                &|cx, _| cx.cancel(),
                &|plan, _, i, d| {
                    loaded.lock().unwrap().push(i);
                    load_input(plan, i, d)
                },
            );
            assert_eq!(env.exit().code(), 2);
            assert_eq!(meter_outcome(&path, &env), "cancelled");
            assert_eq!(stepped_of(&path), 0);
            let mut seen = loaded.lock().unwrap().clone();
            seen.sort_unstable();
            assert_eq!(seen, vec![0, 1, 2]);
            let Outcome::Completed { result, .. } = env.outcome() else {
                panic!("expected cancelled completed-with-findings envelope");
            };
            verify_replay(&Tree::parse(body.as_bytes()).unwrap(), result.tree()).unwrap();
            let rows = result
                .tree()
                .get("batch")
                .and_then(|b| b.get("rows"))
                .and_then(Tree::as_array)
                .unwrap();
            assert_eq!(rows.len(), 3);
            for (world, row) in rows.iter().enumerate() {
                assert_eq!(
                    row.get("world").and_then(Tree::as_int53),
                    Some(world as i64)
                );
                assert_eq!(row.get("status").and_then(Tree::as_str), Some("cancelled"));
                assert_eq!(row.get("steps").and_then(Tree::as_int53), Some(0));
                assert_eq!(row.get("initial_digest"), row.get("terminal_digest"));
            }
        }

        // 5. Two-worker concurrent mid-batch expiry against BOTH active workers: both workers
        //    load worlds 0 and 1 before entering step_world; atomic ExpireAfterCancelPolls(6)
        //    guarantees exact delta of 5 completed steps across both workers, never loads 2..3.
        {
            #[derive(Default)]
            struct Phase {
                loaded: [bool; 2],
                aborted: bool,
            }
            const WAIT_LIMIT: Duration = Duration::from_secs(5);
            let phase = (Mutex::new(Phase::default()), Condvar::new());
            let abort_phase = || {
                let (lock, cvar) = &phase;
                lock.lock().unwrap().aborted = true;
                cvar.notify_all();
            };
            let wait_both_loaded = |who: usize| -> Result<(), String> {
                let (lock, cvar) = &phase;
                let guard = lock.lock().unwrap();
                let (guard, timeout) = cvar
                    .wait_timeout_while(guard, WAIT_LIMIT, |p| {
                        !(p.loaded[0] && p.loaded[1]) && !p.aborted
                    })
                    .unwrap();
                if guard.loaded[0] && guard.loaded[1] {
                    Ok(())
                } else {
                    Err(format!(
                        "2-worker concurrent load handshake (worker {who}) failed (timed_out={}, aborted={}, loaded={:?})",
                        timeout.timed_out(),
                        guard.aborted,
                        guard.loaded,
                    ))
                }
            };

            let path = store();
            let body = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":4,"seconds":"0.02","seed":"101","workers":2}"#;
            let loaded = Mutex::new(Vec::new());
            let handshake_err = Mutex::new(None::<String>);
            let (digest, env) = run_metered(
                &path,
                body,
                "mw-two-workers-exact-5",
                &|_, control| control.set_expire_after_cancel_polls(6),
                &|plan, _, i, d| {
                    loaded.lock().unwrap().push(i);
                    let input = match load_input(plan, i, d) {
                        Ok(input) => input,
                        Err(err) => {
                            abort_phase();
                            return Err(err);
                        }
                    };
                    if i < 2 {
                        {
                            let (lock, cvar) = &phase;
                            lock.lock().unwrap().loaded[i] = true;
                            cvar.notify_all();
                        }
                        if let Err(msg) = wait_both_loaded(i) {
                            abort_phase();
                            *handshake_err.lock().unwrap() = Some(msg);
                            return Err(unmapped("2-worker concurrent load handshake timeout"));
                        }
                    }
                    Ok(input)
                },
            );
            if let Some(msg) = handshake_err.lock().unwrap().take() {
                panic!("concurrent handshake failed: {msg}");
            }
            assert_eq!(env.exit().code(), 4);
            assert_eq!(env.refusal().map(|r| r.code.as_str()), Some("FROB-REF-702"));
            assert_eq!(meter_outcome(&path, &env), "timed-out");
            assert_eq!(stepped_of(&path), 5);
            let mut seen = loaded.lock().unwrap().clone();
            seen.sort_unstable();
            assert_eq!(seen, vec![0, 1]);
            let ledger = m0::open(&path).unwrap();
            let run_id = format!("r:{digest}");
            assert!(
                ledger
                    .get_committed(TableId::Run, run_id.as_bytes())
                    .unwrap()
                    .is_none()
            );
            assert!(
                ledger
                    .get_committed(
                        TableId::Meta,
                        m0::request_key("local", "mw-two-workers-exact-5")
                            .unwrap()
                            .as_bytes(),
                    )
                    .unwrap()
                    .is_none()
            );
        }

        // 6. Reversed-index 2-worker regression (SilverBadger #57062): world 0 completes 10 steps,
        //    lower index 1 returns BudgetExpired before load_input(1), while higher index 2
        //    materializes a real FROB-REF-802 load fault. Even though 1 < 2 makes RefereeBatch
        //    return BudgetExpired, sim_run/batch.rs preserves the real FROB-REF-802 fault and
        //    world 0's exact 10 completed steps, and never loads worlds 1 or 3.
        {
            #[derive(Default)]
            struct Phase {
                world1_before_check: bool,
                world2_expired: bool,
                aborted: bool,
            }
            const WAIT_LIMIT: Duration = Duration::from_secs(5);
            let phase = (Mutex::new(Phase::default()), Condvar::new());
            let abort_phase = || {
                let (lock, cvar) = &phase;
                lock.lock().unwrap().aborted = true;
                cvar.notify_all();
            };
            let wait_for = |label: &'static str, pred: fn(&Phase) -> bool| -> Result<(), String> {
                let (lock, cvar) = &phase;
                let guard = lock.lock().unwrap();
                let (guard, timeout) = cvar
                    .wait_timeout_while(guard, WAIT_LIMIT, |p| !pred(p) && !p.aborted)
                    .unwrap();
                if pred(&guard) {
                    Ok(())
                } else {
                    Err(format!(
                        "reversed-index handshake `{label}` failed (timed_out={}, aborted={}, world1_before_check={}, world2_expired={})",
                        timeout.timed_out(),
                        guard.aborted,
                        guard.world1_before_check,
                        guard.world2_expired,
                    ))
                }
            };

            let path = store();
            let body = r#"{"design":"quadruped-12","hold":"home","tier":"batch-cpu","worlds":4,"seconds":"0.02","seed":"101","workers":2}"#;
            let loaded = Mutex::new(Vec::new());
            let handshake_err = Mutex::new(None::<String>);
            let (digest, env) = run_metered_guarded(
                &path,
                body,
                "mw-lower-budget-higher-fault",
                &|_, _| {},
                &|_, i| {
                    if i == 1 {
                        {
                            let (lock, cvar) = &phase;
                            lock.lock().unwrap().world1_before_check = true;
                            cvar.notify_all();
                        }
                        if let Err(msg) =
                            wait_for("world-1-wait-world-2-expired", |p| p.world2_expired)
                        {
                            abort_phase();
                            *handshake_err.lock().unwrap() = Some(msg);
                        }
                    }
                },
                &|plan, control, i, d| {
                    loaded.lock().unwrap().push(i);
                    if i == 0 {
                        return match load_input(plan, i, d) {
                            Ok(input) => Ok(input),
                            Err(err) => {
                                abort_phase();
                                Err(err)
                            }
                        };
                    }
                    if i == 2 {
                        if let Err(msg) = wait_for("world-2-wait-world-1-before-check", |p| {
                            p.world1_before_check
                        }) {
                            abort_phase();
                            *handshake_err.lock().unwrap() = Some(msg);
                            return Err(unmapped("world-2 handshake timeout"));
                        }
                        control.expire_now();
                        {
                            let (lock, cvar) = &phase;
                            lock.lock().unwrap().world2_expired = true;
                            cvar.notify_all();
                        }
                        return Err(bad_input("design", "higher-index-2-fault", "a valid scene"));
                    }
                    load_input(plan, i, d)
                },
            );
            if let Some(msg) = handshake_err.lock().unwrap().take() {
                panic!("concurrent handshake failed: {msg}");
            }
            assert_eq!(env.exit().code(), 3);
            assert_eq!(env.refusal().map(|r| r.code.as_str()), Some("FROB-REF-802"));
            assert_eq!(meter_outcome(&path, &env), "failed");
            assert_eq!(stepped_of(&path), 10);
            let mut seen = loaded.lock().unwrap().clone();
            seen.sort_unstable();
            assert_eq!(seen, vec![0, 2]);
            let ledger = m0::open(&path).unwrap();
            let run_id = format!("r:{digest}");
            assert!(
                ledger
                    .get_committed(TableId::Run, run_id.as_bytes())
                    .unwrap()
                    .is_none()
            );
            assert!(
                ledger
                    .get_committed(
                        TableId::Meta,
                        m0::request_key("local", "mw-lower-budget-higher-fault")
                            .unwrap()
                            .as_bytes(),
                    )
                    .unwrap()
                    .is_none()
            );
        }
    }
}

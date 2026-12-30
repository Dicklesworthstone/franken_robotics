//! `control.synth` (RC2-14): the baseline controller of a robot file, worked out from the robot itself and tried out on
//! a level floor.
//!
//! The rule of the robot's class gives the controller. One drive ahead shows whether it works, and unless `limits` is
//! `skip` a short search finds the largest tilt, speed and slope that it masters.
use super::{auto::Decides, plant::Simulated};
use crate::{
    dispatch::{DispatchCx, HandlerContext, Preflight, ResolvedRequest},
    envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree},
    handlers::{
        design::{self, real},
        sim_run::{
            is_robot_file,
            referee::bad_input,
            scene::{Floor, RobotInput, contact_profile, step_length},
            stack_guard::{num, object, text, unmapped},
        },
    },
    operator::argument_fields,
};
use frob_control::baseline::{
    Input, Plant, Shift, TABLE, Timing,
    balance::NAMES,
    classify,
    pilot::{self, Largest, Limits, No, Pilot, Trial},
};
use frob_core::{
    evidence::{ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, Scope, TierMeet},
    id::hash_blob,
    refusal::Repair,
};
use frob_fsim::{
    mechanism::Mechanism,
    referee::{
        Rational,
        profile::{ContactProfile, ProfileRow},
        scene::{RefereeScene, SceneOptions},
    },
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// Friction of the level floor on which the controller is made and tried out: that of `sim run --scene flat`.
const FRICTION: f64 = 0.8;
/// The way ahead of the trial drive, in robot lengths.
const WAY: f64 = 6.;
/// Left of the wall limit for writing the answer.
const TO_FINISH: Duration = Duration::from_secs(10);
/// Rest after the drive, in which the robot must come to a stop.
const REST_S: f64 = 3.;
pub(super) const NOTE: &str = "a failure under the baseline is not a verdict on the design";

struct Checked {
    path: String,
    model_id: String,
    document: Tree,
    /// Or why the file has no mechanism that the rules can read.
    mechanism: Result<Mechanism, String>,
    scene: RefereeScene,
    step: Rational,
    gravity: f64,
    decides: Decides,
    profile: &'static ProfileRow,
    sweep: bool,
    require: bool,
}

pub(super) fn prepare(
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let checked = check(req, Path::new("."))?;
    Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
        finish(cx, req, checked)
    })))
}

fn check(req: &ResolvedRequest, root: &Path) -> Result<Checked, HandlerFault> {
    frob_fsim::require(&[frob_fsim::Group::Referee]).map_err(|r| HandlerFault::Refused {
        code: "FROB-REF-790".into(),
        fields: RefusalFields::of(&r),
    })?;
    let string = |name| req.args.get(name).and_then(Tree::as_str);
    let path = string("design").unwrap_or_default();
    if !is_robot_file(path) {
        return Err(bad_input(
            "design",
            path,
            "a relative path to a .fbot, MJCF or URDF robot",
        ));
    }
    let profile = contact_profile(string("contact_profile"))?;
    let opened = design::open(root, path, "design")?;
    let document = design::metadata(&opened)?;
    let input = RobotInput::document(opened, true)?;
    let options = SceneOptions {
        profile: profile.profile.clone(),
        ..SceneOptions::default()
    };
    let alone = input.standing(None, &options, None)?.scene;
    let level = Floor::Level(FRICTION);
    let scene = input.standing(Some(&level), &options, None)?.scene;
    let step_s = scene.facts().step_s;
    let (_, _, step) = step_length(step_s)?;
    let down = gravity(&scene)?;
    Ok(Checked {
        path: path.to_owned(),
        model_id: input.model_id,
        document,
        mechanism: alone.mechanism(),
        scene,
        step,
        gravity: down,
        decides: input.decides.settled(step_s),
        profile,
        sweep: string("limits") != Some("skip"),
        require: req.args.get("require").and_then(Tree::as_bool) == Some(true),
    })
}

/// The rules hold for a robot that stands on a level floor.
pub(super) fn gravity(scene: &RefereeScene) -> Result<f64, HandlerFault> {
    let [x, y, down] = scene.facts().gravity_m_s2;
    if x != 0. || y != 0. || !(down.is_finite() && down < 0.) {
        return Err(bad_input(
            "design",
            &format!("gravity [{x}, {y}, {down}] m/s2"),
            "gravity straight down",
        ));
    }
    Ok(-down)
}

pub(super) fn describe_profile(profile: &ContactProfile) -> Tree {
    object([
        ("name", text(&profile.name)),
        ("digest", text(profile.digest())),
    ])
}

/// The identity of a controller: everything that it was made from, and its numbers.
pub(super) fn identity(
    model_id: &str,
    profile: Tree,
    timing: Tree,
    (gravity, friction): (f64, f64),
    controller: Tree,
) -> Result<String, HandlerFault> {
    let made_from = object([
        ("format", text("frob.control.baseline/1")),
        ("model_id", text(model_id)),
        ("contact_profile", profile),
        ("timing", timing),
        ("gravity_m_s2", real(gravity)),
        ("floor_friction", real(friction)),
        ("weights", text(format!("{TABLE:?}"))),
        ("controller", controller),
    ]);
    let bytes = made_from.to_canonical().map_err(unmapped)?;
    Ok(format!("c:{}", hash_blob(bytes.as_bytes())))
}

fn largest(found: Largest) -> Tree {
    object([
        ("passed", real(found.passed)),
        ("failed", found.failed.map_or(Tree::Null, real)),
    ])
}

fn limits(found: &Limits) -> Tree {
    object([
        ("tilt_rad", found.tilt_rad.map_or(Tree::Null, largest)),
        ("speed_m_s", largest(found.speed_m_s)),
        ("slope_rad", largest(found.slope_rad)),
        ("runs", num(found.runs)),
    ])
}

fn trial(t: &Trial, arrived: bool) -> Tree {
    object([
        ("arrived", Tree::Bool(arrived)),
        ("fell", Tree::Bool(t.fell)),
        ("seconds", real(t.seconds)),
        ("gone_m", real(t.gone_m)),
        ("mean_error_m", real(t.mean_error_m)),
        ("most_error_m", real(t.most_error_m)),
        ("end_error_m", real(t.end_error_m)),
        ("end_speed_m_s", real(t.end_speed_m_s)),
        ("worst_tilt_rad", real(t.worst_tilt_rad)),
    ])
}

/// The numbers that make this controller this controller.
pub(super) fn gains(pilot: &Pilot) -> Tree {
    let length = ("length_m", real(pilot.length_m()));
    match pilot {
        Pilot::Balancing(c) => {
            let k = &c.regulator.gain;
            let rows = (0..k.rows())
                .map(|r| Tree::Arr((0..k.cols()).map(|i| real(k.get(r, i))).collect()))
                .collect();
            object([
                length,
                ("rule", text("linear-quadratic regulator")),
                ("state", Tree::Arr(NAMES.iter().map(|n| text(*n)).collect())),
                ("gain", Tree::Arr(rows)),
                ("riccati_residual", real(c.regulator.residual)),
                ("balance_lean_rad", real(c.lean_rad)),
            ])
        }
        Pilot::Rolling(c) => object([
            length,
            ("rule", text("path tracking by wheel speed")),
            (
                "gain",
                Tree::Arr(c.gains.iter().map(|&x| real(x)).collect()),
            ),
            ("turn_ratio", real(c.turn_ratio)),
        ]),
        Pilot::Walking(c) => object([
            length,
            (
                "rule",
                text("contact forces, a step clock and capture-point steps"),
            ),
            ("unit_of_time_s", real(c.time_s)),
        ]),
    }
}

/// What the synthesis came to.
struct Made {
    class: Option<&'static str>,
    travels: bool,
    outcome: &'static str,
    reason: Option<String>,
    /// Class and kind of a failure.
    failure: Option<(&'static str, &'static str)>,
    mode: Option<String>,
    controller: Tree,
    speed_m_s: Option<f64>,
    trial: Tree,
    limits: Tree,
    synthesis_s: f64,
    cancelled: bool,
}

impl Made {
    fn none(outcome: &'static str, reason: String) -> Self {
        Self {
            class: None,
            travels: false,
            outcome,
            reason: Some(reason),
            failure: None,
            mode: None,
            controller: Tree::Null,
            speed_m_s: None,
            trial: Tree::Null,
            limits: Tree::Null,
            synthesis_s: 0.,
            cancelled: false,
        }
    }
}

const OK: &str = "ok";
const FAILED: &str = "synthesized-failed";
const NOT: &str = "not-synthesizable";

fn synthesize(
    cx: &DispatchCx,
    m: &Mechanism,
    plant: &mut Simulated,
    inputs: &[Input],
    c: (Timing, f64, bool),
) -> Result<Made, HandlerFault> {
    let (timing, gravity, sweep) = c;
    // A run that reaches its wall limit is refused as a whole. Stopping a little before it keeps what was found.
    let stop = || {
        cx.is_cancelled()
            || cx
                .ends_at()
                .is_some_and(|d| d.saturating_duration_since(Instant::now()) < TO_FINISH)
    };
    let clock = Instant::now();
    let made = pilot::synthesize(m, inputs, timing, gravity, FRICTION, plant);
    let synthesis_s = clock.elapsed().as_secs_f64();
    let (class, mut pilot) = match made {
        Ok(made) => made,
        Err(No::NotSynthesizable { reason, mode }) => {
            return Ok(Made {
                class: classify(m, inputs).ok().map(|class| class.name()),
                mode,
                synthesis_s,
                ..Made::none(NOT, reason)
            });
        }
        Err(No::Failed { reason }) => {
            return Ok(Made {
                class: classify(m, inputs).ok().map(|class| class.name()),
                failure: Some(("synthesis", "numerical")),
                synthesis_s,
                ..Made::none(FAILED, reason)
            });
        }
    };
    let speed = pilot.usual_speed(gravity);
    let length = pilot.length_m();
    let start = pilot.start(0.);
    let drive = |pilot: &mut Pilot, plant: &mut Simulated| {
        plant.place(&start, &Shift::default())?;
        let here = plant.sense()?;
        let way = if class.travels() { WAY * length } else { 0. };
        let course = pilot.ahead(&here, way, speed, gravity);
        let go_on = |_, _: &_, _: &_| !stop();
        pilot::run(
            pilot,
            plant,
            (inputs, timing),
            &course,
            (&start, REST_S),
            go_on,
        )
    };
    let mut made = Made {
        class: Some(class.name()),
        travels: class.travels(),
        outcome: OK,
        reason: None,
        failure: None,
        mode: None,
        controller: gains(&pilot),
        speed_m_s: class.travels().then_some(speed),
        trial: Tree::Null,
        limits: Tree::Null,
        synthesis_s,
        cancelled: false,
    };
    let drove = drive(&mut pilot, plant);
    if stop() {
        made.cancelled = true;
        made.outcome = FAILED;
        made.failure = Some(("cancelled", "budget"));
        made.reason = Some("the run was stopped before the trial drive ended".into());
        return Ok(made);
    }
    match drove {
        Ok(t) => {
            let arrived = t.arrived(length, gravity);
            made.trial = trial(&t, arrived);
            if !arrived {
                made.outcome = FAILED;
                made.failure = Some((if t.fell { "fell" } else { "off-course" }, "physical"));
                made.reason = Some(if t.fell {
                    format!("it fell {:.2} s into the trial drive", t.seconds)
                } else {
                    format!(
                        "the trial drive ended {:.3} m off its course at {:.3} m/s",
                        t.end_error_m, t.end_speed_m_s
                    )
                });
            }
        }
        Err(reason) => {
            made.outcome = FAILED;
            made.failure = Some(("engine", "numerical"));
            made.reason = Some(reason);
        }
    }
    if sweep && made.outcome == OK && class.travels() {
        let how = (inputs, timing);
        match pilot::limits(&mut pilot, plant, how, gravity, || !stop()) {
            // A search that was cut short has found nothing it could vouch for.
            _ if stop() => {
                made.cancelled = true;
                made.reason = Some("the run was stopped before the search for limits ended".into());
            }
            Ok(found) => made.limits = limits(&found),
            Err(e) => return Err(unmapped(format!("the search for limits stopped: {e}"))),
        }
    }
    Ok(made)
}

fn finish(cx: &DispatchCx, req: &ResolvedRequest, c: Checked) -> Result<Envelope, HandlerFault> {
    let clock = Instant::now();
    // A file whose drives or joints the rules cannot read has no route either.
    let read = c.mechanism.and_then(|m| {
        let plant = Simulated::new(c.scene, c.step)?;
        let links: Vec<String> = m.links.iter().map(|l| l.name.clone()).collect();
        let inputs = plant.inputs(&links)?;
        Ok((m, plant, inputs))
    });
    let made = match read {
        Ok((m, mut plant, inputs)) => {
            let how = (c.decides.timing(), c.gravity, c.sweep);
            synthesize(cx, &m, &mut plant, &inputs, how)?
        }
        Err(reason) => Made::none(NOT, reason),
    };
    if c.require && made.outcome == NOT {
        let reason = made.reason.unwrap_or_default();
        let mut fields = argument_fields("design", &reason);
        fields.observed = made.class.unwrap_or("no class that a rule covers").into();
        fields.required = "a robot for which the baseline has a rule".into();
        fields.repairs = vec![
            Repair::with_detail(
                format!("frob design check {} --json", c.path),
                "names what a template's fields would have to be",
            ),
            Repair::new("Leave out --require to read the reason as a result."),
        ];
        return Err(HandlerFault::Refused {
            code: "FROB-REF-421".into(),
            fields,
        });
    }
    let timing = c.decides.describe();
    let profile = describe_profile(&c.profile.profile);
    let controller_id = if made.controller == Tree::Null {
        Tree::Null
    } else {
        let from = (c.gravity, FRICTION);
        let numbers = made.controller.clone();
        text(identity(
            &c.model_id,
            profile.clone(),
            timing.clone(),
            from,
            numbers,
        )?)
    };
    let maybe = |x: Option<&str>| x.map_or(Tree::Null, text);
    let failure = made.failure.map_or(Tree::Null, |(class, kind)| {
        object([("class", text(class)), ("kind", text(kind))])
    });
    let answer = vec![
        ("design", text(&c.path)),
        ("document", c.document),
        ("model_id", text(&c.model_id)),
        ("tier", text("referee")),
        (
            "status",
            text(if made.cancelled {
                "cancelled"
            } else {
                "completed"
            }),
        ),
        ("class", maybe(made.class)),
        ("travels", Tree::Bool(made.travels)),
        ("outcome", text(made.outcome)),
        ("reason", maybe(made.reason.as_deref())),
        ("failure", failure),
        ("mode", maybe(made.mode.as_deref())),
        ("fallbacks", Tree::Arr(Vec::new())),
        ("controller_id", controller_id),
        ("controller", made.controller),
        ("timing", timing),
        ("contact_profile", profile),
        ("gravity_m_s2", real(c.gravity)),
        ("floor_friction", real(FRICTION)),
        ("speed_m_s", made.speed_m_s.map_or(Tree::Null, real)),
        ("trial", made.trial),
        ("limits", made.limits),
        ("note", text(NOTE)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ];
    let mut answer: Vec<(String, Tree)> =
        answer.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    let digest = Tree::Obj(answer.clone()).to_canonical().map_err(unmapped)?;
    let digest = hash_blob(digest.as_bytes());
    // Wall time is no part of the result.
    answer.push(("digest".into(), text(digest)));
    answer.push(("synthesis_s".into(), real(made.synthesis_s)));
    answer.push(("wall_s".into(), real(clock.elapsed().as_secs_f64())));

    let claims = ClaimProduct::synthetic_leaf(
        ClaimKind::Performance,
        InputRef::new(digest, "/result"),
        Scope::default(),
        TierMeet::Referee,
        DetClass::D2PerBackend,
        FlagSet::new(),
    );
    let evidence = EvidenceBlock::from_claim_product(&claims, &c.model_id).map_err(unmapped)?;
    let body = JsonBody::from_term(&Tree::Obj(answer)).map_err(unmapped)?;
    if made.outcome == OK && !made.cancelled {
        Envelope::completed(&req.verb, body, evidence, Cost::ZERO)
    } else {
        Envelope::completed_with_findings(&req.verb, body, evidence, Cost::ZERO)
    }
    .map_err(unmapped)
}

#[cfg(test)]
#[path = "synth_tests.rs"]
mod tests;

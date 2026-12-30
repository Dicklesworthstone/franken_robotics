//! Reconstruct the contact run from its original inputs, then check each
//! chunk of the integration before exposing any display data (RC2-27).

use frob_chronicle::m0::{FsqliteLedger, TableId};
use frob_chronicle::replay::{self, Clock, Signals};
use frob_core::motor::MOST_PARTS;
use frob_core::refusal::{Repair, RetryPolicy};
use frob_fsim::referee::batch::BatchControl;
use frob_fsim::referee::scene::SceneContact;
use frob_fsim::referee::scene::replay::{Geometry, JointReadings, Pose, SceneShape};

use super::super::stack_guard::{enforce_same_stack, parse_stored_stack};
use super::*;
use crate::handlers::documents::{self, Export, MAX_DOCUMENT_BYTES, MAX_FILE_BYTES};

const EXPORT: &str = "telemetry.export-html";
const REPAIR: &str =
    "frob sim run quadruped-12 --tier referee --hold home --seconds 10 --key replay-quad --json";

pub(in crate::handlers) struct ExportTrace {
    pub inputs: ExportInputs,
    pub header: Tree,
    pub samples: Tree,
    pub data: Tree,
    pub blocks: [Vec<u8>; 2],
}

fn mismatch(observed: impl ToString, required: impl ToString) -> HandlerFault {
    let mut fields = argument_fields("run", "stored scene replay mismatch");
    fields.observed = observed.to_string();
    fields.required = required.to_string();
    fields.repairs = vec![Repair::new(REPAIR)];
    refused("FROB-REF-802", fields)
}

fn unsupported(observed: &str) -> HandlerFault {
    let mut fields = argument_fields("run", "not implemented in this build");
    fields.observed = observed.into();
    fields.required = "a completed referee contact run within the single-page budget".into();
    fields.repairs = vec![Repair::new(REPAIR)];
    fields.retry = RetryPolicy::Never;
    refused("FROB-REF-724", fields)
}

fn exportable(row: &Tree) -> Result<(), HandlerFault> {
    for name in [
        "execution_authorized",
        "hardware_safety_signoff",
        "sim_to_real_certified",
    ] {
        let kind = match row.get(name) {
            Some(Tree::Bool(false)) => continue,
            Some(Tree::Bool(true)) => "true",
            None => "missing",
            _ => "not-false",
        };
        let mut fields = argument_fields(name, "authorization-flags-missing-or-not-false");
        fields.observed = format!("{kind}:{name}");
        fields.required = "false".into();
        fields.retry = RetryPolicy::Never;
        fields.repairs = vec![Repair::new(REPAIR)];
        return Err(refused("FROB-REF-816", fields));
    }
    Ok(())
}

/// Refuses to show a record that is private, sealed, or not to be passed on.
pub(in crate::handlers) fn access(row: &Tree) -> Result<(), HandlerFault> {
    for (key, allowed, code, reason) in [
        ("private", false, "FROB-REF-731", "missing-scope"),
        (
            "export_allowed",
            true,
            "FROB-REF-733",
            "licence-forbids-export",
        ),
        ("blinded", false, "FROB-REF-840", "sealed confirmation data"),
    ] {
        if row.get(key).is_some_and(|v| v.as_bool() != Some(allowed)) {
            let mut fields = argument_fields(key, reason);
            fields.observed = reason.into();
            fields.required = "a public, unsealed run with permission to export".into();
            fields.repairs = vec![Repair::new(REPAIR)];
            return Err(refused(code, fields));
        }
    }
    Ok(())
}

fn required<'a>(row: &'a Tree, key: &str) -> Result<&'a Tree, HandlerFault> {
    row.get(key).ok_or_else(|| mismatch("missing field", key))
}

fn string<'a>(row: &'a Tree, key: &str) -> Result<&'a str, HandlerFault> {
    required(row, key)?
        .as_str()
        .ok_or_else(|| mismatch("invalid string", key))
}

/// The rows used to authorize and reconstruct one run. Source bytes and
/// chunks are checked by digest. A commit for a different run in this ledger
/// has no bearing on this page. An absent source on a legacy run does.
#[derive(PartialEq, Eq)]
pub(in crate::handlers) struct ExportInputs {
    run: String,
    record: Vec<u8>,
    episode: Vec<u8>,
    source: Option<Vec<u8>>,
}

impl ExportInputs {
    fn read(ledger: &FsqliteLedger, run: &str) -> Result<Self, HandlerFault> {
        let row = |table, key: &str| {
            ledger
                .get_committed(table, key.as_bytes())
                .map_err(|_| mismatch("unreadable row", key))?
                .ok_or_else(|| mismatch("missing row", key))
        };
        Ok(Self {
            run: run.to_owned(),
            record: row(TableId::Run, run)?,
            episode: row(TableId::Episode, &m0::episode_key(run))?,
            source: source_row(ledger, run)?,
        })
    }

    pub(in crate::handlers) fn verify(&self, ledger: &FsqliteLedger) -> Result<(), HandlerFault> {
        if Self::read(ledger, &self.run)? != *self {
            return Err(mismatch("run changed during export", &self.run));
        }
        Ok(())
    }
}

pub(in crate::handlers) fn source_row(
    ledger: &FsqliteLedger,
    run: &str,
) -> Result<Option<Vec<u8>>, HandlerFault> {
    ledger
        .get_committed(TableId::Meta, replay::source_key(run).as_bytes())
        .map_err(|_| mismatch("unreadable source", run))
}

fn row(bytes: &[u8], key: &str) -> Result<Tree, HandlerFault> {
    let tree = Tree::parse(bytes).map_err(|_| mismatch("invalid row", key))?;
    access(&tree)?;
    let stack = parse_stored_stack(&tree, &BUILT_UNDER, EXPORT)?;
    enforce_same_stack(&stack, &BUILT_UNDER, EXPORT)?;
    Ok(tree)
}

struct Source {
    robot: RobotInput,
    hold: Option<String>,
    legacy: bool,
}

pub(in crate::handlers) fn retained_blob(
    ledger: &FsqliteLedger,
    digest: &str,
    limit: u64,
) -> Result<Vec<u8>, HandlerFault> {
    if Blake3::from_hex(digest).is_err() {
        return Err(mismatch("invalid robot blob digest", "a BLAKE3 digest"));
    }
    let bytes = ledger
        .get_committed(TableId::Meta, replay::blob_key(digest).as_bytes())
        .map_err(|_| mismatch("unreadable robot blob", digest))?
        .ok_or_else(|| mismatch("missing robot blob", digest))?;
    if bytes.len() as u64 > limit || hash_blob(&bytes).to_hex() != digest {
        return Err(mismatch("damaged or oversized robot blob", digest));
    }
    Ok(bytes)
}

fn supplied_robot(
    root: &Export,
    path: &str,
    argument: &str,
    manifest: &Tree,
) -> Result<RobotInput, HandlerFault> {
    if !super::super::is_robot_file(path) {
        return Err(bad_input(
            argument,
            "file extension",
            ".xml, .mjcf, .urdf or .fbot",
        ));
    }
    let file = documents::read_from(root.project(), path, argument)?;
    // A pre-document run can only match a raw file, extension, and raw model
    // identity. Decide before invoking the import path or reading any assets.
    if path.ends_with(".xml") || path.ends_with(".urdf") {
        let mjcf = path.ends_with(".xml");
        let raw = model_identity(hash_blob(file.as_bytes()), mjcf, None)?;
        if raw == string(manifest, "model_id")? {
            return RobotInput::legacy(file, mjcf);
        }
    }
    let opened = design::supplied(root.project(), path, argument, &file)?;
    RobotInput::document(opened, manifest.get("ground").is_some())
}

/// Never interpret a persisted string as a local pathname. Even a supplied
/// replacement must bind to both the content digest and the format/model id.
fn load_source(
    ledger: &FsqliteLedger,
    run: &str,
    manifest: &Tree,
    stored: Option<&[u8]>,
    supplied: Option<(&Export, &str)>,
    argument: &str,
) -> Result<Source, HandlerFault> {
    let design = string(manifest, "design")?;
    let model_id = string(manifest, "model_id")?;
    let meta = stored
        .map(|bytes| Tree::parse(bytes).map_err(|_| mismatch("invalid source", run)))
        .transpose()?;
    let legacy = meta.is_none();
    let hold = meta
        .as_ref()
        .and_then(|m| m.get("hold"))
        .map(|h| {
            h.as_str()
                .map(str::to_owned)
                .ok_or_else(|| mismatch("invalid hold", run))
        })
        .transpose()?;
    let robot = SceneRobot::ALL
        .into_iter()
        .find(|robot| robot.as_str() == design);
    let robot = if let Some(robot) = robot {
        if supplied.is_some()
            || meta
                .as_ref()
                .is_some_and(|m| m.get("design").is_some() || m.get("document").is_some())
        {
            return Err(bad_input(
                argument,
                "file supplied",
                "no file for a catalog robot",
            ));
        }
        RobotInput::catalog(robot)?
    } else {
        let hex = design
            .strip_prefix("file:")
            .ok_or_else(|| unsupported("unknown design"))?;
        if Blake3::from_hex(hex).is_err() {
            return Err(mismatch("invalid file digest", run));
        }
        if let Some(src) = &meta
            && string(src, "design")? != design
        {
            return Err(mismatch("wrong robot file", design));
        }
        if let Some((root, path)) = supplied {
            supplied_robot(root, path, argument, manifest)?
        } else if let Some(src) = &meta {
            if src.get("document").is_some() {
                let digest = string(src, "document")?;
                let bytes = retained_blob(ledger, digest, MAX_DOCUMENT_BYTES)?;
                let mut opened =
                    design::retained(&bytes, &|key, limit| retained_blob(ledger, key, limit))?;
                if manifest.get("motors").is_some() {
                    opened.cards = motor_cards(ledger, string(manifest, "motors")?)?;
                }
                RobotInput::document(opened, manifest.get("ground").is_some())?
            } else {
                // Raw robot-file/1 rows written without a design document.
                let key = format!("sim.run/robot-file/1/{design}");
                let bytes = ledger
                    .get_committed(TableId::Meta, key.as_bytes())
                    .map_err(|_| mismatch("unreadable robot file", design))?
                    .ok_or_else(|| mismatch("missing robot file", design))?;
                if bytes.len() as u64 > MAX_FILE_BYTES || hash_blob(&bytes).to_hex() != hex {
                    return Err(mismatch("damaged or oversized robot file", design));
                }
                RobotInput::legacy(
                    String::from_utf8(bytes).map_err(|_| mismatch("invalid UTF-8", design))?,
                    string(src, "format")? == "mjcf",
                )?
            }
        } else {
            let mut fields = argument_fields(argument, "robot file not retained with this run");
            fields.observed = format!("{run} lacks {design}");
            fields.required =
                format!("original design and assets matching {design} and {model_id}");
            let repair = if argument == "run" {
                REPAIR.to_owned()
            } else {
                format!(
                    "frob telemetry export-html {run} --source robot.xml --out replay.html --json"
                )
            };
            fields.repairs = vec![Repair::new(repair)];
            return Err(refused("FROB-REF-802", fields));
        }
    };
    if robot.name != design || robot.model_id != model_id {
        if supplied.is_some() {
            return Err(bad_input(argument, &robot.model_id, model_id));
        }
        return Err(mismatch(&robot.model_id, model_id));
    }
    if let Some(src) = &meta
        && string(src, "format")? != if robot.is_mjcf { "mjcf" } else { "urdf" }
    {
        return Err(mismatch("wrong robot format", design));
    }
    Ok(Source {
        robot,
        hold,
        legacy,
    })
}

/// The card files of the motors with this digest. A robot whose cards all come with the program has none.
pub(in crate::handlers) fn motor_cards(
    ledger: &FsqliteLedger,
    digest: &str,
) -> Result<motors::Files, HandlerFault> {
    let row = ledger
        .get_committed(TableId::Meta, replay::cards_key(digest).as_bytes())
        .map_err(|_| mismatch("unreadable motor cards", digest))?;
    let Some(row) = row else {
        return Ok(motors::Files::new());
    };
    motors::restored(&row).ok_or_else(|| mismatch("damaged motor cards", digest))
}

fn legacy_targets(manifest: &Tree) -> Option<String> {
    manifest.get("servo")?;
    let mut targets = Vec::new();
    for term in manifest.get("control")?.as_array()? {
        let [joint, value] = term.as_array()? else {
            return None;
        };
        targets.push(format!("{}={}", joint.as_str()?, value.as_f64()?));
    }
    (!targets.is_empty()).then(|| targets.join(","))
}

pub(in crate::handlers) struct Restored {
    pub(in crate::handlers) scene: RefereeScene,
    profile: &'static ProfileRow,
    pub(in crate::handlers) control: Control,
    pub(in crate::handlers) h: Rational,
    step: (i64, i64),
    steps: i64,
    seed: u64,
    model_id: String,
}

/// Match the settings before looking up a robot or accepting a supplied file.
/// This preserves the specific servo/profile refusal even on a broken ledger.
pub(in crate::handlers) struct RecordedScene<'a> {
    manifest: &'a Tree,
    profile: &'static ProfileRow,
}

pub(in crate::handlers) fn reconstruct_scene_kernel<'a>(
    manifest: &'a Tree,
    expected_model_id: &str,
) -> Result<RecordedScene<'a>, HandlerFault> {
    if let Some(servo) = manifest.get("servo") {
        let constant = |key| {
            required(servo, key)?
                .as_f64()
                .ok_or_else(|| mismatch("invalid servo constant", key))
        };
        let effort = constant("full_effort_at")?;
        let damping = constant("damping_time_s")?;
        if effort.to_bits() != SERVO_FULL_EFFORT_AT.to_bits()
            || damping.to_bits() != SERVO_DAMPING_TIME_S.to_bits()
        {
            return Err(mismatch(
                format!("servo(full_effort_at={effort}, damping_time_s={damping})"),
                format!(
                    "servo(full_effort_at={SERVO_FULL_EFFORT_AT}, damping_time_s={SERVO_DAMPING_TIME_S})"
                ),
            ));
        }
    }
    let profile = required(manifest, "contact_profile")?;
    let name = string(profile, "name")?;
    let digest = string(profile, "digest")?;
    let profile = registry_row(name, digest).map_err(|_| {
        mismatch(
            format!("unknown contact profile {name} ({digest})"),
            "the recorded profile and digest",
        )
    })?;
    let model_id = string(manifest, "model_id")?;
    if model_id != expected_model_id {
        return Err(mismatch(model_id, expected_model_id));
    }
    Ok(RecordedScene { manifest, profile })
}

impl RecordedScene<'_> {
    pub(in crate::handlers) fn restore(
        self,
        ledger: &FsqliteLedger,
        run: &str,
        stored: Option<&[u8]>,
        supplied: Option<(&Export, &str)>,
        argument: &str,
    ) -> Result<Restored, HandlerFault> {
        let source = load_source(ledger, run, self.manifest, stored, supplied, argument)?;
        restore(run, self.manifest, source, self.profile)
    }
}

/// Into how many parts a run cut the step of its contact profile. The whole manifest is compared afterwards.
fn recorded_parts(manifest: &Tree, profile: &ContactProfile) -> Result<u32, HandlerFault> {
    let step = required(manifest, "h")?.as_array().unwrap_or_default();
    let [num, den] = step else {
        return Err(mismatch("invalid step", "a numerator and a denominator"));
    };
    let of = |t: &Tree| t.as_int53().and_then(|n| u64::try_from(n).ok());
    let whole = profile.step;
    let parts = of(den)
        .filter(|den| of(num) == Some(whole.num()) && den % whole.den() == 0)
        .and_then(|den| u32::try_from(den / whole.den()).ok())
        .filter(|parts| (1..=MOST_PARTS).contains(parts));
    parts.ok_or_else(|| {
        let required = format!("a part of {}/{} s", whole.num(), whole.den());
        mismatch("invalid step", required)
    })
}

/// Older ledgers have the starting-state digest and named actuator settings
/// but no original hold argument. Only accept a reconstruction whose ENTIRE
/// manifest, including the initial state, agrees with the run id.
fn restore(
    run: &str,
    manifest: &Tree,
    source: Source,
    profile_row: &'static ProfileRow,
) -> Result<Restored, HandlerFault> {
    let model_id = source.robot.model_id.clone();
    let design = string(manifest, "design")?;
    let steps = required(manifest, "steps")?
        .as_int53()
        .filter(|&n| n > 0)
        .ok_or_else(|| mismatch("invalid duration", "a positive number of steps"))?;
    let seed = string(manifest, "seed")?
        .parse::<u64>()
        .map_err(|_| mismatch("invalid seed", "decimal u64"))?;
    let floor = match (manifest.get("world"), manifest.get("ground")) {
        (Some(world), _) => {
            let recipe = world
                .as_str()
                .ok_or_else(|| mismatch("invalid world", "the text of its recipe"))?;
            Some(Floor::World(Arc::new(Terrain::from_recipe(recipe)?)))
        }
        (None, Some(ground)) => {
            let friction = required(ground, "friction")?.as_f64().filter(|&v| v >= 0.);
            Some(Floor::Level(friction.ok_or_else(|| {
                mismatch("invalid floor", "non-negative friction")
            })?))
        }
        (None, None) => None,
    };
    let floor = floor.as_ref();
    let pin = foundation_pin()?;
    let parts = recorded_parts(manifest, &profile_row.profile)?;
    let options = cut(&profile_row.profile, parts)?;
    let auto = manifest.get("controller").is_some();
    let mut holds = vec![source.hold];
    if source.legacy {
        holds.push(Some("home".to_owned()));
        if let Some(targets) = legacy_targets(manifest) {
            holds.push(Some(targets));
        }
    }
    for hold in holds {
        let floor_or_none = || mismatch("no floor", "a controller on its floor");
        let robot = &source.robot;
        let baseline = auto
            .then(|| {
                robot.baseline(
                    floor.ok_or_else(floor_or_none)?,
                    &profile_row.profile,
                    parts,
                )
            })
            .transpose()?;
        let prepared = match baseline {
            Some(_) => source.robot.standing(floor, &options, None),
            None => source.robot.prepare(floor, hold.as_deref(), &options),
        };
        let Prepared {
            mut scene,
            control,
            ground,
            world,
            servos,
        } = match prepared {
            Ok(p) => p,
            Err(_) if source.legacy => continue,
            Err(fault) => return Err(fault),
        };
        let powered = source.robot.power(&mut scene, MotorStart::default())?;
        let facts = scene.facts().clone();
        let control = Control::new(&mut scene, control, baseline.as_ref(), steps as f64)
            .map_err(|r| fault("run", &r))?;
        let named = control.named(&facts.controls);
        let base = facts
            .link_names
            .first()
            .ok_or_else(|| mismatch("empty", "one moving body"))?;
        scene.link_motion(base).map_err(|r| fault("run", &r))?;
        let (n, d, h) = step_length(facts.step_s)?;
        let profile = &profile_row.profile;
        let profile_digest = profile.digest();
        let start_digest = scene.state_digest();
        let restored = SceneManifest {
            design,
            model_id: &model_id,
            foundation_pin: &pin,
            step: (n, d),
            steps,
            seed,
            cone: facts.cone.as_str(),
            contact_profile: (&profile.name, &profile_digest),
            ground,
            world: recipe(world.as_ref()),
            start_digest: &start_digest,
            control: &named,
            controller: control.identity(),
            servo: servos.then_some((SERVO_FULL_EFFORT_AT, SERVO_DAMPING_TIME_S)),
            motors: powered.as_ref().map(|p| p.digest.as_str()),
            stack: BUILT_UNDER,
        };
        if format!("r:{}", restored.digest().map_err(unmapped)?) == run {
            return Ok(Restored {
                scene,
                profile: profile_row,
                control,
                h,
                step: (n, d),
                steps,
                seed,
                model_id,
            });
        }
    }
    Err(mismatch("reconstructed manifest", run))
}

fn numbers<const N: usize, T: ToString>(v: [T; N]) -> Tree {
    Tree::Arr(v.into_iter().map(num).collect())
}

fn transform(p: Pose) -> Tree {
    Tree::Arr(p.xyz.into_iter().chain(p.wxyz).map(num).collect())
}

fn shape(s: SceneShape) -> Tree {
    let (kind, size) = match s.geometry {
        Geometry::Plane => ("plane", Tree::Null),
        Geometry::Box(extents) => ("box", numbers(extents)),
        Geometry::Sphere(radius) => ("sphere", numbers([radius])),
        Geometry::Cylinder {
            radius,
            half_length,
        } => ("cylinder", numbers([radius, half_length])),
        Geometry::Capsule {
            radius,
            half_length,
        } => ("capsule", numbers([radius, half_length])),
        Geometry::Ellipsoid(radii) => ("ellipsoid", numbers(radii)),
        Geometry::Hull {
            vertices,
            triangles,
        } => (
            "hull",
            object([
                (
                    "vertices",
                    Tree::Arr(vertices.into_iter().map(numbers).collect()),
                ),
                (
                    "triangles",
                    Tree::Arr(triangles.into_iter().map(numbers).collect()),
                ),
            ]),
        ),
        Geometry::HeightField { rows, cols, points } => (
            "heightfield",
            object([
                ("rows", num(rows)),
                ("cols", num(cols)),
                (
                    "points",
                    Tree::Arr(points.into_iter().map(numbers).collect()),
                ),
            ]),
        ),
    };
    object([
        ("body", s.link.map_or(Tree::Null, num)),
        ("kind", text(kind)),
        ("size", size),
        ("local", transform(s.local)),
        ("mu", numbers(s.friction)),
    ])
}

/// A contact force is reported on B. When B is the floor the arrow on the
/// robot points the other way. Internal contacts get two opposite arrows.
fn arrows(contacts: &[SceneContact]) -> Vec<Tree> {
    let mut out = Vec::new();
    for c in contacts {
        for (link, sign, other) in [(c.link_a, -1., c.link_b), (c.link_b, 1., c.link_a)] {
            if let Some(id) = link {
                let [x, y, z] = c.position_m;
                let [fx, fy, fz] = c.force_on_b_n.map(|v| v * sign);
                out.push(Tree::Arr(vec![
                    num(id),
                    Tree::Bool(other.is_none()),
                    num(x),
                    num(y),
                    num(z),
                    num(fx),
                    num(fy),
                    num(fz),
                    Tree::Bool(c.sliding),
                ]));
            }
        }
    }
    out
}

fn sample_frames(run: &str, count: usize) -> Vec<usize> {
    // Choose one frame at a pseudorandom offset in each of 20 disjoint
    // intervals. Sample every frame on a very short episode.
    let size = count.min(20);
    (0..size)
        .map(|k| {
            let hash = hash_blob(format!("{run}/{k}").as_bytes());
            let [a, b, c, d, ..] = *hash.as_bytes();
            let offset = u32::from_le_bytes([a, b, c, d]) as usize;
            let start = count * k / size;
            start + offset % (count * (k + 1) / size - start)
        })
        .collect()
}

#[derive(Default)]
struct Capture {
    frames: Vec<Tree>,
    anchor: [i32; 3],
    timeline: Vec<u8>,
    poses: Vec<[f64; 7]>,
    samples: Vec<Tree>,
    signals: Signals,
    events: Vec<Tree>,
    contacts: usize,
}

impl Capture {
    fn observe(&mut self, tick: i64, contacts: &[SceneContact], joints: JointReadings) {
        let current = Signals {
            slip: contacts.iter().any(|c| c.sliding),
            limit: joints.limit_active,
            ..Signals::default()
        };
        for kind in self.signals.advance(current) {
            self.events
                .push(object([("tick", num(tick)), ("kind", text(kind))]));
        }
    }

    fn frame(
        &mut self,
        scene: &mut RefereeScene,
        tick: i64,
        contacts: &[SceneContact],
        joints: JointReadings,
        kinetic: Option<f64>,
        checks: &[usize],
    ) -> Result<(), HandlerFault> {
        self.contacts = self.contacts.saturating_add(contacts.len());
        if self.contacts > replay::EXPORT_BUDGET / 18 {
            return Err(unsupported("contact data exceeds the page budget"));
        }
        // The envelope samples take the independent, named-link path before
        // packing. A swapped order in the vectorized path fails the browser check.
        let index = self.frames.len();
        if checks.binary_search(&index).is_ok() {
            let mut exact = Vec::new();
            for name in &scene.facts().link_names.clone() {
                let motion = scene.link_motion(name).map_err(|r| fault("run", &r))?;
                exact.push(transform(Pose {
                    xyz: motion.position_m,
                    wxyz: motion.quat_wxyz,
                }));
            }
            self.samples.push(object([
                ("frame", num(index)),
                ("tick", num(tick)),
                ("poses", Tree::Arr(exact)),
            ]));
        }
        scene
            .replay_poses(&mut self.poses)
            .map_err(|r| fault("run", &r))?;
        if index == 0 {
            let &[x, y, z, ..] = self
                .poses
                .first()
                .ok_or_else(|| mismatch("no root position", "a robot with a floating base"))?;
            self.anchor = replay::anchor_cell([x, y, z])
                .ok_or_else(|| mismatch("invalid root position", "a finite, in-range pose"))?;
        }
        for &pose in &self.poses {
            replay::append_pose(&mut self.timeline, self.anchor, pose)
                .ok_or_else(|| mismatch("unrepresentable pose", "a finite pose within 0.1 mm"))?;
        }
        let channels = [
            joints.angle_rad,
            joints.travel_m,
            joints.torque_nm,
            joints.force_n,
            kinetic,
        ];
        self.frames.push(Tree::Arr(vec![
            num(tick),
            Tree::Arr(arrows(contacts)),
            Tree::Arr(
                channels
                    .into_iter()
                    .map(|v| v.map_or(Tree::Null, num))
                    .collect(),
            ),
        ]));
        Ok(())
    }
}

fn verify_chunk(
    recorded: &Tree,
    index: usize,
    start: i64,
    stop: i64,
    digest: &str,
) -> Result<(), HandlerFault> {
    let expected = object([
        ("index", num(index)),
        ("tick_range", numbers([start, stop])),
        ("state_digest", text(digest)),
    ]);
    if recorded != &expected && !recorded.same_value(&expected) {
        return Err(mismatch(
            format!("replay chunk {index} at tick {stop}: {digest}"),
            format!("recorded digest and range of chunk {index}"),
        ));
    }
    Ok(())
}

fn capture(
    cx: &DispatchCx,
    run: &str,
    restored: &mut Restored,
    episode: &Tree,
) -> Result<Capture, HandlerFault> {
    let Restored {
        scene,
        control,
        h,
        step,
        steps,
        seed,
        model_id,
        ..
    } = restored;
    let (n, d) = *step;
    let steps = *steps;
    let chunks = required(episode, "chunks")?
        .as_array()
        .ok_or_else(|| mismatch("missing trace", run))?;
    let seconds = reduced(steps as u128 * n as u128, d as u128)
        .ok_or_else(|| mismatch("invalid duration", run))?;
    if string(episode, "run_id")? != run
        || string(episode, "model_id")? != model_id.as_str()
        || string(episode, "outcome")? != "completed"
        || string(episode, "seed")? != seed.to_string()
        || required(episode, "world")?.as_int53() != Some(0)
        || required(episode, "episode")?.as_int53() != Some(0)
        || required(episode, "steps")?.as_int53() != Some(steps)
        || !required(episode, "sim_seconds")?.same_value(&numbers([seconds.0, seconds.1]))
        || chunks.len() as i64 != (steps - 1) / m0::CHUNK_STEPS + 1
    {
        return Err(mismatch("episode identity, duration or chunk count", run));
    }
    let clock = Clock::new(*step, steps).ok_or_else(|| mismatch("invalid clock", run))?;
    let count = clock
        .frame_count()
        .ok_or_else(|| unsupported("too many frames"))?;
    let row_bytes =
        count.saturating_mul(replay::ROW_BYTES.saturating_mul(scene.facts().link_names.len()));
    if replay::encoded_len(row_bytes) > replay::EXPORT_BUDGET {
        return Err(unsupported("pose data exceeds the page budget"));
    }
    let checks = sample_frames(run, count);
    let mut out = Capture {
        timeline: Vec::with_capacity(row_bytes),
        frames: Vec::with_capacity(count),
        ..Capture::default()
    };
    let initial = scene.replay_joints();
    out.frame(scene, 0, &[], initial, None, &checks)?;
    for (index, (begin, end)) in chunk_ranges(steps).enumerate() {
        if cx.is_cancelled() {
            return Err(mismatch("export cancelled", "completed replay"));
        }
        for tick in begin + 1..=end {
            let report = control.step(scene, *h).map_err(|r| fault("run", &r))?;
            let contacts = scene.contacts();
            let joints = scene.replay_joints();
            out.observe(tick, &contacts, joints);
            if clock.keep(tick) {
                out.frame(
                    scene,
                    tick,
                    &contacts,
                    joints,
                    Some(report.energy.kinetic),
                    &checks,
                )?;
            }
        }
        verify_chunk(&chunks[index], index, begin, end, &scene.state_digest())?;
        if out.events.len() > replay::EXPORT_BUDGET / 20 {
            return Err(unsupported("event data exceeds the page budget"));
        }
    }
    if out.timeline.len() != row_bytes || out.frames.len() != count {
        return Err(mismatch(
            "incomplete replay",
            "one transform per displayed body and tick",
        ));
    }
    let digest = scene.state_digest();
    if string(episode, "final_state_digest")? != digest {
        return Err(mismatch(digest, string(episode, "final_state_digest")?));
    }
    Ok(out)
}

pub(in crate::handlers) fn replay_for_export(
    cx: &DispatchCx,
    ledger: &FsqliteLedger,
    root: &Export,
    run: &str,
    argument: &str,
    supplied: Option<&str>,
) -> Result<ExportTrace, HandlerFault> {
    let Some(id) = run.strip_prefix("r:") else {
        return Err(unsupported("a cell or another non-run identifier"));
    };
    if Blake3::from_hex(id).is_err() {
        return Err(mismatch(
            "malformed run id",
            "r: followed by 64 lowercase hex digits",
        ));
    }
    let inputs = ExportInputs::read(ledger, run)?;
    let record = row(&inputs.record, run)?;
    let manifest = required(&record, "manifest")?;
    access(manifest)?;
    exportable(manifest)?;
    if !m0::SCENE_KERNELS.contains(&string(manifest, "kernel")?) {
        return Err(unsupported("a run outside the referee contact kernel"));
    }
    let hash = hash_blob(manifest.to_canonical().map_err(unmapped)?.as_bytes());
    if hash.to_hex() != id
        || string(&record, "run_id")? != run
        || string(&record, "manifest_hash")? != id
        || string(&record, "state")? != "completed"
    {
        return Err(mismatch("run identity or state", run));
    }
    let episode = row(&inputs.episode, &m0::episode_key(run))?;
    let design = string(manifest, "design")?;
    let recorded = reconstruct_scene_kernel(manifest, string(&episode, "model_id")?)?;
    let mut restored = recorded.restore(
        ledger,
        run,
        inputs.source.as_deref(),
        supplied.map(|path| (root, path)),
        argument,
    )?;
    let shapes = restored
        .scene
        .replay_shapes()
        .map_err(|r| fault("run", &r))?;
    let fixed = Tree::Arr(
        shapes
            .iter()
            .filter(|s| s.link.is_none())
            .cloned()
            .map(shape)
            .collect(),
    );
    let facts = restored.scene.facts().clone();
    let gravity = numbers(facts.gravity_m_s2);
    let world = object([
        ("gravity_m_s2", gravity.clone()),
        ("shapes", fixed),
        (
            "ground",
            manifest.get("ground").cloned().unwrap_or(Tree::Null),
        ),
    ]);
    let world_id = format!(
        "w:{}",
        hash_blob(world.to_canonical().map_err(unmapped)?.as_bytes())
    );
    let capture = capture(cx, run, &mut restored, &episode)?;
    // Preserve the limitations shown by sim.run. The manifest pins the
    // name/digest, and the matched registry row supplies its known defects.
    let profile = required(manifest, "contact_profile")?;
    let (failing_laws, defects) = restored.profile.known_at(restored.h);
    let header = object([
        ("run", text(run)),
        ("design", text(design)),
        ("model_id", text(&restored.model_id)),
        ("world_id", text(world_id)),
        (
            "contact_profile",
            object([
                ("name", required(profile, "name")?.clone()),
                ("digest", required(profile, "digest")?.clone()),
                ("failing_laws", strings(failing_laws)),
                ("defects", strings(&defects)),
            ]),
        ),
        ("evidence_class", text("Estimated")),
        ("tier", text("referee")),
        ("determinism", text("D2")),
        ("reality", text("no-claim")),
        ("stack_receipt", text(BUILT_UNDER.receipt)),
        ("step_s", numbers([restored.step.0, restored.step.1])),
        ("steps", num(restored.steps)),
        ("frame_count", num(capture.frames.len())),
        ("fps", num(replay::FPS)),
        ("mass_kg", num(facts.mass_kg)),
        ("gravity_m_s2", gravity),
        (
            "weight_n",
            num(facts.mass_kg * dot(facts.gravity_m_s2, facts.gravity_m_s2).sqrt()),
        ),
        (
            "final_state_digest",
            required(&episode, "final_state_digest")?.clone(),
        ),
        ("events", Tree::Arr(capture.events)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    let parents = restored
        .scene
        .replay_parents()
        .into_iter()
        .map(|p| p.map_or(Tree::Null, num));
    let data = object([
        ("header", header.clone()),
        ("world", num(0)),
        ("episode", num(0)),
        ("forks", Tree::Arr(Vec::new())),
        ("anchor_cell", numbers(capture.anchor)),
        ("tick_range", numbers([0, restored.steps])),
        ("frame_period_s", numbers([1, replay::FPS])),
        ("chunks", required(&episode, "chunks")?.clone()),
        (
            "named_ticks",
            Tree::Arr(vec![
                object([("name", text("start")), ("tick", num(0)), ("frame", num(0))]),
                object([
                    ("name", text("end")),
                    ("tick", num(restored.steps)),
                    ("frame", num(capture.frames.len() - 1)),
                ]),
            ]),
        ),
        ("links", strings(&facts.link_names)),
        ("parents", Tree::Arr(parents.collect())),
        ("shapes", Tree::Arr(shapes.into_iter().map(shape).collect())),
    ]);
    let channels = Tree::Arr(capture.frames).to_canonical().map_err(unmapped)?;
    Ok(ExportTrace {
        inputs,
        header,
        samples: Tree::Arr(capture.samples),
        data,
        blocks: [capture.timeline, channels.as_bytes().to_vec()],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal<T>(answer: Result<T, HandlerFault>) -> String {
        match answer {
            Err(HandlerFault::Refused { code, .. }) => Ok(code),
            Err(other) => Err(format!("unexpected fault {other:?}")),
            Ok(_) => Err("accepted an invalid source".into()),
        }
        .expect("typed refusal")
    }

    #[test]
    fn recorded_contact_settings_are_selected_by_name_and_digest() {
        let registry = ContactProfiles::builtin();
        let row = registry
            .profiles
            .iter()
            .find(|row| row.profile.name != registry.default)
            .expect("alternate profile");
        let input = |digest: &str| {
            object([
                ("model_id", text("original model")),
                (
                    "contact_profile",
                    object([("name", text(&row.profile.name)), ("digest", text(digest))]),
                ),
            ])
        };
        let manifest = input(&row.profile.digest());
        let pinned = reconstruct_scene_kernel(&manifest, "original model")
            .expect("recorded settings")
            .profile;
        assert_eq!(pinned, row);
        let (file, mjcf) = SceneRobot::Quadruped12.file();
        let options = SceneOptions {
            profile: pinned.profile.clone(),
            ..SceneOptions::default()
        };
        let prepared = prepare_with_options(file, mjcf, false, None, Some("home"), &options)
            .expect("prepare recorded scene");
        assert_eq!(prepared.scene.profile(), &row.profile);
        let step = |num_s: i64, den_s: i64| {
            // The row that `sim.run` stores, so that a field of another name shows here.
            let run = SceneManifest {
                design: "quadruped-12",
                model_id: "original model",
                foundation_pin: "",
                step: (num_s, den_s),
                steps: 1,
                seed: 0,
                cone: "",
                contact_profile: ("", ""),
                ground: None,
                world: None,
                start_digest: "",
                control: &[],
                controller: None,
                servo: None,
                motors: None,
                stack: BUILT_UNDER,
            };
            let row = run.run_row("r:0", "completed").expect("a stored run");
            let row = Tree::parse(row.as_bytes()).expect("a JSON object");
            recorded_parts(required(&row, "manifest")?, &pinned.profile)
        };
        let whole = i64::try_from(pinned.profile.step.den()).unwrap();
        for parts in [1, 4, MOST_PARTS] {
            assert_eq!(step(1, whole * i64::from(parts)).unwrap(), parts);
        }
        for (num_s, den_s) in [
            (2, whole),
            (1, whole + 1),
            (1, 0),
            (1, whole * i64::from(MOST_PARTS) * 2),
        ] {
            assert_eq!(
                refusal(step(num_s, den_s)),
                "FROB-REF-802",
                "{num_s}/{den_s}"
            );
        }
        let changed = input(&registry.default_row().profile.digest());
        assert_eq!(
            refusal(reconstruct_scene_kernel(&changed, "original model")),
            "FROB-REF-802"
        );
        assert_eq!(
            refusal(reconstruct_scene_kernel(&manifest, "different model")),
            "FROB-REF-802"
        );
    }

    #[test]
    fn only_explicit_false_flags_and_exportable_records_pass() {
        let keys = [
            "execution_authorized",
            "hardware_safety_signoff",
            "sim_to_real_certified",
        ];
        let flags = object(keys.map(|key| (key, Tree::Bool(false))));
        exportable(&flags).expect("all false");
        for key in keys {
            let missing = Tree::Obj(
                keys.into_iter()
                    .filter(|other| *other != key)
                    .map(|other| (other.into(), Tree::Bool(false)))
                    .collect(),
            );
            assert_eq!(refusal(exportable(&missing)), "FROB-REF-816");
            for value in [Tree::Bool(true), Tree::Null, text("false")] {
                let invalid = object(keys.map(|name| {
                    (
                        name,
                        if name == key {
                            value.clone()
                        } else {
                            Tree::Bool(false)
                        },
                    )
                }));
                assert_eq!(refusal(exportable(&invalid)), "FROB-REF-816");
            }
        }
        for (key, allowed, code) in [
            ("private", false, "FROB-REF-731"),
            ("export_allowed", true, "FROB-REF-733"),
            ("blinded", false, "FROB-REF-840"),
        ] {
            access(&object([(key, Tree::Bool(allowed))])).expect("public record");
            for value in [Tree::Bool(!allowed), Tree::Null] {
                assert_eq!(refusal(access(&object([(key, value)]))), code);
            }
        }
    }
}

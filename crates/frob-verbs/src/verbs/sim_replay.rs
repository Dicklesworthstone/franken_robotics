//! `frob sim replay`: deterministic replay of a recorded Chronicle episode from tick zero
//! and chunk-by-chunk bitwise digest verification (`BD-203`, `VERBS-sim`, `N33a-06`).

// Handlers return frob-core's public `Refusal` envelope (248 bytes) unboxed, as other verbs do.
#![allow(clippy::result_large_err)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use frob_chronicle::m0::{self, CHUNK_STEPS, TICKS_PER_SECOND, TableId};
use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::{Blake3, hash_blob};
use frob_core::refusal::{Repair, RetryPolicy};
use frob_core::stack::{BUILT_UNDER, StackIdentity};
use frob_fsim::referee::profile::{ContactProfile, ContactProfiles};
use frob_fsim::referee::scene::{
    RefereeScene, SERVO_DAMPING_TIME_S, SERVO_FULL_EFFORT_AT, SceneOptions, SceneRobot,
};
use frob_fsim::referee::{
    CatalogRobot, InProcRefereeDynamics, ModelFacts, Rational, RefereeDynamics, RefereeModel,
    digest, new_referee_dynamics,
};

#[cfg(feature = "conformance")]
use super::sim_run::referee::perturb_one_ulp;
use super::sim_run::referee::{bad_input, chunk_ranges, foundation_pin, model_identity};
use super::sim_run::scene::step_length;
use super::sim_run::stack_guard::{
    conflict_803, enforce_same_stack, num, object, parse_stored_stack, stack_identity_tree, text,
    unmapped,
};
use crate::dispatch::{
    DispatchCx, HandlerContext, HandlerTable, Preflight, ResolvedRequest,
    in_process::CheckedHandler,
};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree};
use crate::operator::argument_fields;

pub(super) fn register(table: &mut HandlerTable) {
    table.register("sim.replay", Arc::new(CheckedHandler(prepare)));
}

fn refused(code: &str, fields: RefusalFields) -> HandlerFault {
    HandlerFault::Refused {
        code: code.into(),
        fields,
    }
}

fn unavailable(parameter: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(parameter, "not implemented in this build");
    fields.observed = observed.into();
    fields.required = required.into();
    fields.retry = RetryPolicy::Never;
    fields.repairs = vec![Repair::new(
        "Use frob sim replay --run <run_id> --world 0 --key <k> --json for a recorded referee run",
    )];
    refused("FROB-REF-724", fields)
}

fn missing_identity(parameter: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(parameter, "recorded identity missing or unrecoverable");
    fields.observed = observed.into();
    fields.required = required.into();
    fields.retry = RetryPolicy::AfterChange;
    fields.repairs = vec![Repair::new(
        "Restore the chronicle record or re-run the simulation that produced this episode",
    )];
    refused("FROB-REF-802", fields)
}

fn replay_request_key(principal: &str, key: &str) -> Result<String, HandlerFault> {
    let bytes = Tree::Arr(vec![text(principal), text("sim.replay"), text(key)])
        .to_canonical()
        .map_err(unmapped)?;
    Ok(format!("sim.replay/key/{}", hash_blob(bytes.as_bytes())))
}

#[derive(Debug, Clone)]
struct ReplayTarget {
    run_id: String,
    run_digest: Blake3,
    episode_key: String,
}

#[derive(Debug, Clone)]
struct StoredChunk {
    index: usize,
    begin: i64,
    end: i64,
    state_digest: String,
}

// One value per run, already boxed as part of `PreparedReplay`.
#[allow(clippy::large_enum_variant)]
enum ReplayKernel {
    FreeG1 {
        dyns: InProcRefereeDynamics,
        model: RefereeModel,
        facts: ModelFacts,
        perturbed: bool,
    },
    ContactScene {
        scene: RefereeScene,
        control: Vec<f64>,
        h: Rational,
    },
}

struct PreparedReplay {
    target: ReplayTarget,
    model_id: String,
    seed: u64,
    steps: i64,
    backend: String,
    kernel_name: String,
    foundation_pin: String,
    stored_chunks: Vec<StoredChunk>,
    stored_final_digest: String,
    kernel: ReplayKernel,
    stack: StackIdentity,
    ledger_path: PathBuf,
    request_key: Option<String>,
}

enum ReplayOrPrepared {
    Replay(Box<Envelope>),
    Prepared(Box<PreparedReplay>),
}

fn parse_run_id(raw: &str, field: &str) -> Result<Blake3, HandlerFault> {
    raw.strip_prefix("r:")
        .and_then(|hex| Blake3::from_hex(hex).ok())
        .ok_or_else(|| {
            missing_identity(
                field,
                raw,
                "a recorded run id r:<64-hex> in the chronicle ledger",
            )
        })
}

fn resolve_target(req: &ResolvedRequest) -> Result<ReplayTarget, HandlerFault> {
    let episode_arg = req.args.get("episode").and_then(Tree::as_str);
    let run_arg = req.args.get("run").and_then(Tree::as_str);
    let world_arg = req.args.get("world").and_then(Tree::as_int53);

    if let Some(ep) = episode_arg {
        if ep.ends_with(".fmcw") {
            return Err(unavailable(
                "episode",
                ep,
                "a recorded episode id (<run_id>/<world>/<episode>); .fmcw replay lands in N26a-19",
            ));
        }
        let mut parts = ep.split('/');
        let (Some(run_part), Some(world_part), Some(ep_part), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(bad_input(
                "episode",
                ep,
                "an episode id of the form r:<64-hex>/<world>/<episode>",
            ));
        };
        let run_digest = parse_run_id(run_part, "episode")?;
        let world = world_part
            .parse::<u64>()
            .map_err(|_| bad_input("episode", ep, "a non-negative decimal world index"))?;
        let _episode_idx = ep_part
            .parse::<u64>()
            .map_err(|_| bad_input("episode", ep, "a non-negative decimal episode index"))?;
        if let Some(explicit_run) = run_arg
            && explicit_run != run_part
        {
            return Err(bad_input(
                "episode",
                ep,
                "an episode whose run prefix matches --run",
            ));
        }
        if let Some(explicit_world) = world_arg
            && u64::try_from(explicit_world).ok() != Some(world)
        {
            return Err(bad_input(
                "episode",
                ep,
                "an episode whose world index matches --world",
            ));
        }
        return Ok(ReplayTarget {
            run_id: run_part.to_owned(),
            run_digest,
            episode_key: ep.to_owned(),
        });
    }

    let run_part = run_arg.ok_or_else(|| bad_input("run", "", "a recorded run id"))?;
    let world_i64 =
        world_arg.ok_or_else(|| bad_input("world", "", "a non-negative world index"))?;
    let world = u64::try_from(world_i64).map_err(|_| {
        bad_input(
            "world",
            &world_i64.to_string(),
            "a non-negative world index",
        )
    })?;
    let run_digest = parse_run_id(run_part, "run")?;
    Ok(ReplayTarget {
        run_id: run_part.to_owned(),
        run_digest,
        episode_key: format!("{run_part}/{world}/0"),
    })
}

fn parse_stored_chunks(episode: &Tree) -> Result<Vec<StoredChunk>, HandlerFault> {
    let raw_chunks = episode
        .get("chunks")
        .and_then(Tree::as_array)
        .ok_or_else(|| unmapped("stored episode row is missing `chunks` array"))?;
    if raw_chunks.is_empty() {
        return Err(unmapped("stored episode row has empty `chunks` array"));
    }
    let mut out = Vec::with_capacity(raw_chunks.len());
    for entry in raw_chunks {
        let index_i64 = entry
            .get("index")
            .and_then(Tree::as_int53)
            .ok_or_else(|| unmapped("stored chunk is missing `index`"))?;
        let index = usize::try_from(index_i64)
            .map_err(|_| unmapped("stored chunk `index` must be non-negative"))?;
        let range = entry
            .get("tick_range")
            .and_then(Tree::as_array)
            .filter(|a| a.len() == 2)
            .ok_or_else(|| unmapped("stored chunk is missing 2-element `tick_range`"))?;
        let begin = range[0]
            .as_int53()
            .ok_or_else(|| unmapped("stored chunk `tick_range[0]` must be int53"))?;
        let end = range[1]
            .as_int53()
            .ok_or_else(|| unmapped("stored chunk `tick_range[1]` must be int53"))?;
        let state_digest = entry
            .get("state_digest")
            .and_then(Tree::as_str)
            .ok_or_else(|| unmapped("stored chunk is missing `state_digest`"))?
            .to_owned();
        out.push(StoredChunk {
            index,
            begin,
            end,
            state_digest,
        });
    }
    Ok(out)
}

fn parse_fraction_pair(tree: &Tree, field: &str) -> Result<(i64, i64), HandlerFault> {
    let arr = tree
        .get(field)
        .and_then(Tree::as_array)
        .filter(|a| a.len() == 2)
        .ok_or_else(|| unmapped(format!("stored manifest missing 2-element `{field}`")))?;
    let num_s = arr[0]
        .as_int53()
        .ok_or_else(|| unmapped(format!("stored manifest `{field}[0]` must be int53")))?;
    let den_s = arr[1]
        .as_int53()
        .ok_or_else(|| unmapped(format!("stored manifest `{field}[1]` must be int53")))?;
    Ok((num_s, den_s))
}

fn build_replay_answer(
    result: &Tree,
    has_findings: bool,
    seed: u64,
    model_id: &str,
    run_digest: Blake3,
    stack: StackIdentity,
) -> Result<Envelope, HandlerFault> {
    let claims = ClaimProduct::estimated(
        ClaimKind::KnownAnswer,
        InputRef::new(run_digest, "/result"),
        Scope::default(),
        TierMeet::Referee,
        DetClass::D2PerBackend,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence = EvidenceBlock::from_claim_product(&claims, model_id)
        .map_err(unmapped)?
        .with_seed(seed);
    let build = if has_findings {
        Envelope::completed_with_findings
    } else {
        Envelope::completed
    };
    let env = build(
        "sim.replay",
        JsonBody::from_term(result).map_err(unmapped)?,
        evidence,
        Cost::ZERO,
    )
    .map_err(unmapped)?;
    #[cfg(test)]
    let env = env.restamped(stack);
    #[cfg(not(test))]
    debug_assert_eq!(stack, BUILT_UNDER);
    Ok(env)
}

fn verify_and_build_idempotent_replay(
    stored: &[u8],
    req: &ResolvedRequest,
    current_stack: StackIdentity,
    target: &ReplayTarget,
) -> Result<Envelope, HandlerFault> {
    let receipt = Tree::parse(stored).map_err(|e| unmapped(e.message))?;
    let expected_digest = receipt
        .get("request_digest")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored sim.replay receipt missing `request_digest`"))?;
    if expected_digest != req.digest.to_hex() {
        return Err(conflict_803(
            "key already binds a different sim.replay request",
            req.digest.to_hex(),
            expected_digest,
        ));
    }
    let stored_stack =
        parse_stored_stack(&receipt, &current_stack, "sim.replay idempotent replay")?;
    enforce_same_stack(
        &stored_stack,
        &current_stack,
        "sim.replay idempotent replay",
    )?;

    let stored_ep = receipt
        .get("episode_key")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored sim.replay receipt missing `episode_key`"))?;
    if stored_ep != target.episode_key {
        return Err(conflict_803(
            "key already binds a different episode",
            &target.episode_key,
            stored_ep,
        ));
    }
    let model_id = receipt
        .get("model_id")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored sim.replay receipt missing `model_id`"))?;
    let seed = receipt
        .get("seed")
        .and_then(Tree::as_str)
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| unmapped("stored sim.replay receipt missing valid `seed`"))?;
    let has_findings = receipt
        .get("has_findings")
        .and_then(Tree::as_bool)
        .ok_or_else(|| unmapped("stored sim.replay receipt missing `has_findings`"))?;
    let result = receipt
        .get("result")
        .ok_or_else(|| unmapped("stored sim.replay receipt missing `result`"))?;
    Ok(build_replay_answer(
        result,
        has_findings,
        seed,
        model_id,
        target.run_digest,
        stored_stack,
    )?
    .replayed())
}

enum StartPose<'a> {
    Loaded,
    HomeKeyframe,
    Joints(&'a [(&'a str, f64)]),
}

fn build_scene_candidate(
    file: &str,
    is_mjcf: bool,
    pose: StartPose<'_>,
    has_servo: bool,
    ground: Option<(f64, f64, i32)>,
    profile: &ContactProfile,
) -> Result<RefereeScene, HandlerFault> {
    let options = SceneOptions {
        profile: profile.clone(),
        ..SceneOptions::default()
    };
    let mut scene = if is_mjcf {
        RefereeScene::from_mjcf(file, &options)
    } else {
        RefereeScene::from_urdf(file, &options)
    }
    .map_err(|r| bad_input("run", &r.reason, "a scene the referee can load"))?;
    match pose {
        StartPose::Loaded => {}
        StartPose::HomeKeyframe => {
            scene
                .apply_keyframe("home")
                .map_err(|r| bad_input("run", &r.reason, "a valid home keyframe"))?;
        }
        StartPose::Joints(pairs) => {
            scene
                .start_at(pairs)
                .map_err(|r| bad_input("run", &r.reason, "valid joint pose from manifest"))?;
        }
    }
    if has_servo {
        scene
            .add_effort_servos()
            .map_err(|r| bad_input("run", &r.reason, "effort servos for recorded scene"))?;
    }
    if let Some((height_m, friction, priority)) = ground {
        scene
            .add_ground_with_priority(height_m, friction, priority)
            .map_err(|r| bad_input("run", &r.reason, "recorded ground parameters"))?;
    }
    Ok(scene)
}

fn reconstruct_scene_kernel(
    manifest: &Tree,
    expected_model_id: &str,
) -> Result<ReplayKernel, HandlerFault> {
    let design = manifest
        .get("design")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored scene manifest missing `design`"))?;
    let robot = SceneRobot::ALL
        .into_iter()
        .find(|r| r.as_str() == design)
        .ok_or_else(|| {
            missing_identity(
                "run",
                design,
                "a catalog robot (g1 or quadruped-12); external robot files require stored snapshots",
            )
        })?;
    let (file, is_mjcf) = robot.file();
    let model = object([
        ("file", text(hash_blob(file.as_bytes()))),
        ("format", text(if is_mjcf { "mjcf" } else { "urdf" })),
    ]);
    let computed_model_id = format!(
        "m:{}",
        hash_blob(model.to_canonical().map_err(unmapped)?.as_bytes())
    );
    if computed_model_id != expected_model_id {
        return Err(missing_identity(
            "run",
            &computed_model_id,
            expected_model_id,
        ));
    }

    let (num_s, den_s) = parse_fraction_pair(manifest, "h")?;
    let cone = manifest
        .get("cone")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored scene manifest missing `cone`"))?;
    let cp = manifest
        .get("contact_profile")
        .ok_or_else(|| unmapped("stored scene manifest missing `contact_profile`"))?;
    let cp_name = cp
        .get("name")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored contact_profile missing `name`"))?;
    let cp_digest = cp
        .get("digest")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored contact_profile missing `digest`"))?;
    let start_digest = manifest
        .get("start_digest")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored scene manifest missing `start_digest`"))?;
    let has_servo = match manifest.get("servo") {
        None => false,
        Some(s) => {
            let full_effort_at = s
                .get("full_effort_at")
                .and_then(Tree::as_f64)
                .ok_or_else(|| unmapped("stored manifest `servo.full_effort_at` missing"))?;
            let damping_time_s = s
                .get("damping_time_s")
                .and_then(Tree::as_f64)
                .ok_or_else(|| unmapped("stored manifest `servo.damping_time_s` missing"))?;
            if full_effort_at.to_bits() != SERVO_FULL_EFFORT_AT.to_bits()
                || damping_time_s.to_bits() != SERVO_DAMPING_TIME_S.to_bits()
            {
                return Err(bad_input(
                    "run",
                    &format!(
                        "servo(full_effort_at={full_effort_at}, damping_time_s={damping_time_s})"
                    ),
                    &format!(
                        "servo(full_effort_at={SERVO_FULL_EFFORT_AT}, damping_time_s={SERVO_DAMPING_TIME_S})"
                    ),
                ));
            }
            true
        }
    };
    let ground = match manifest.get("ground") {
        None => None,
        Some(g) => {
            let height_m = g
                .get("height_m")
                .and_then(Tree::as_f64)
                .ok_or_else(|| unmapped("stored manifest `ground.height_m` missing"))?;
            let friction = g
                .get("friction")
                .and_then(Tree::as_f64)
                .ok_or_else(|| unmapped("stored manifest `ground.friction` missing"))?;
            let priority_i64 = g
                .get("priority")
                .and_then(Tree::as_int53)
                .ok_or_else(|| unmapped("stored manifest `ground.priority` missing"))?;
            let priority = i32::try_from(priority_i64)
                .map_err(|_| unmapped("stored manifest `ground.priority` out of i32 range"))?;
            Some((height_m, friction, priority))
        }
    };

    let raw_control = manifest
        .get("control")
        .and_then(Tree::as_array)
        .ok_or_else(|| unmapped("stored scene manifest missing `control` array"))?;
    let mut control_names = Vec::with_capacity(raw_control.len());
    let mut control_values = Vec::with_capacity(raw_control.len());
    for pair in raw_control {
        let items = pair
            .as_array()
            .filter(|a| a.len() == 2)
            .ok_or_else(|| unmapped("stored manifest control entry must be [name, value]"))?;
        let name = items[0]
            .as_str()
            .ok_or_else(|| unmapped("stored manifest control name must be string"))?;
        let value = items[1]
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| unmapped("stored manifest control value must be finite f64"))?;
        control_names.push(name.to_owned());
        control_values.push(value);
    }

    // The scene is solved again under the contact profile it was recorded with (RC2-12).
    let profile = ContactProfiles::builtin()
        .profiles
        .iter()
        .map(|row| &row.profile)
        .find(|p| p.name == cp_name && p.digest() == cp_digest)
        .ok_or_else(|| {
            bad_input(
                "run",
                &format!("{cp_name}:{cp_digest} (recorded contact profile)"),
                "a contact profile of registries/contact_profiles.toml, unchanged since the run",
            )
        })?;

    // Try starting poses in order: (1) loaded pose, (2) `home` keyframe if defined, and
    // (3) `--hold joint=value,...` from the manifest's servo `control` targets. Accept a candidate
    // only when its `state_digest()` matches the recorded `start_digest` bit-for-bit.
    let mut scene =
        build_scene_candidate(file, is_mjcf, StartPose::Loaded, has_servo, ground, profile)?;
    if scene.state_digest() != start_digest && scene.keyframe_control("home").is_some() {
        let home_scene = build_scene_candidate(
            file,
            is_mjcf,
            StartPose::HomeKeyframe,
            has_servo,
            ground,
            profile,
        )?;
        if home_scene.state_digest() == start_digest {
            scene = home_scene;
        }
    }
    if scene.state_digest() != start_digest && has_servo && !control_names.is_empty() {
        let joint_pairs: Vec<(&str, f64)> = control_names
            .iter()
            .zip(control_values.iter())
            .map(|(name, &val)| (name.as_str(), val))
            .collect();
        if let Ok(joint_scene) = build_scene_candidate(
            file,
            is_mjcf,
            StartPose::Joints(&joint_pairs),
            has_servo,
            ground,
            profile,
        ) && joint_scene.state_digest() == start_digest
        {
            scene = joint_scene;
        }
    }

    if scene.facts().cone.as_str() != cone {
        return Err(bad_input("run", scene.facts().cone.as_str(), cone));
    }
    let (live_n, live_d, h) = step_length(scene.facts().step_s)?;
    if (live_n, live_d) != (num_s, den_s) {
        return Err(bad_input(
            "run",
            &format!("{live_n}/{live_d}"),
            &format!("{num_s}/{den_s}"),
        ));
    }
    if scene.state_digest() != start_digest {
        return Err(missing_identity(
            "episode",
            &scene.state_digest(),
            &format!("initial state matching start_digest {start_digest}"),
        ));
    }
    if scene.facts().controls != control_names {
        return Err(bad_input(
            "run",
            "control-layout-mismatch",
            "control names matching recorded manifest",
        ));
    }

    Ok(ReplayKernel::ContactScene {
        scene,
        control: control_values,
        h,
    })
}

fn prepare(req: &ResolvedRequest, ctx: &HandlerContext<'_>) -> Result<Preflight, HandlerFault> {
    let meter = ctx.meter();
    match prepare_at(req, meter.path(), BUILT_UNDER)? {
        ReplayOrPrepared::Replay(env) => Ok(Preflight::Replay(env)),
        ReplayOrPrepared::Prepared(prepared) => {
            Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
                finish(cx, req, *prepared, || {})
            })))
        }
    }
}

fn prepare_at(
    req: &ResolvedRequest,
    ledger_path: &Path,
    stack: StackIdentity,
) -> Result<ReplayOrPrepared, HandlerFault> {
    if req.common.estimate_only {
        return Err(unavailable("estimate_only", "true", "false"));
    }
    let target = resolve_target(req)?;
    frob_fsim::require(&[frob_fsim::Group::Referee])
        .map_err(|r| refused("FROB-REF-790", RefusalFields::of(&r)))?;

    // RC2-47: never open or create a missing ledger when refusing.
    if !ledger_path.exists() {
        return Err(missing_identity(
            "episode",
            &target.episode_key,
            "a recorded episode in an existing chronicle ledger",
        ));
    }

    let request_key = req
        .common
        .idempotency_key
        .as_deref()
        .map(|k| replay_request_key(&req.principal, k))
        .transpose()?;
    let ledger = m0::open(ledger_path).map_err(unmapped)?;
    if let Some(key) = &request_key
        && let Some(stored) = ledger
            .get_committed(TableId::Meta, key.as_bytes())
            .map_err(unmapped)?
    {
        let env = verify_and_build_idempotent_replay(&stored, req, stack, &target)?;
        return Ok(ReplayOrPrepared::Replay(Box::new(env)));
    }

    let run_bytes = ledger
        .get_committed(TableId::Run, target.run_id.as_bytes())
        .map_err(unmapped)?
        .ok_or_else(|| {
            missing_identity(
                "run",
                &target.run_id,
                "a recorded run in the chronicle ledger",
            )
        })?;
    let ep_bytes = ledger
        .get_committed(TableId::Episode, target.episode_key.as_bytes())
        .map_err(unmapped)?
        .ok_or_else(|| {
            missing_identity(
                "episode",
                &target.episode_key,
                "a recorded episode in the chronicle ledger",
            )
        })?;

    let run_row = Tree::parse(&run_bytes).map_err(|e| unmapped(e.message))?;
    let ep_row = Tree::parse(&ep_bytes).map_err(|e| unmapped(e.message))?;

    // N33a-06: enforce exact same-stack identity on both the Run and Episode rows.
    let run_stack = parse_stored_stack(&run_row, &stack, "sim.replay run record")?;
    enforce_same_stack(&run_stack, &stack, "sim.replay run record")?;
    let ep_stack = parse_stored_stack(&ep_row, &stack, "sim.replay episode record")?;
    enforce_same_stack(&ep_stack, &stack, "sim.replay episode record")?;

    if run_row.get("run_id").and_then(Tree::as_str) != Some(target.run_id.as_str()) {
        return Err(unmapped(
            "stored run row `run_id` disagrees with lookup key",
        ));
    }
    if ep_row.get("run_id").and_then(Tree::as_str) != Some(target.run_id.as_str()) {
        return Err(unmapped(
            "stored episode row `run_id` disagrees with lookup key",
        ));
    }

    let manifest = run_row
        .get("manifest")
        .ok_or_else(|| unmapped("stored run row missing `manifest`"))?;
    let manifest_canon = manifest.to_canonical().map_err(unmapped)?;
    let recomputed_digest = hash_blob(manifest_canon.as_bytes());
    let stored_manifest_hash = run_row
        .get("manifest_hash")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored run row missing `manifest_hash`"))?;
    if stored_manifest_hash != recomputed_digest.to_hex() || recomputed_digest != target.run_digest
    {
        return Err(unmapped(
            "stored run manifest failed canonical digest integrity check",
        ));
    }

    let current_pin = foundation_pin()?;
    let stored_pin = manifest
        .get("foundation_pin")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored manifest missing `foundation_pin`"))?;
    if stored_pin != current_pin {
        return Err(bad_input(
            "run",
            stored_pin,
            &format!("foundation_pin {current_pin}"),
        ));
    }

    let steps = manifest
        .get("steps")
        .and_then(Tree::as_int53)
        .filter(|&s| s > 0)
        .ok_or_else(|| unmapped("stored manifest missing positive `steps`"))?;
    let chunk_steps = manifest
        .get("chunk_steps")
        .and_then(Tree::as_int53)
        .ok_or_else(|| unmapped("stored manifest missing `chunk_steps`"))?;
    if chunk_steps != CHUNK_STEPS {
        return Err(bad_input(
            "run",
            &chunk_steps.to_string(),
            &CHUNK_STEPS.to_string(),
        ));
    }
    let seed = manifest
        .get("seed")
        .and_then(Tree::as_str)
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| unmapped("stored manifest missing decimal u64 `seed`"))?;
    let model_id = manifest
        .get("model_id")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored manifest missing `model_id`"))?
        .to_owned();
    if let Some(ep_model_id) = ep_row.get("model_id").and_then(Tree::as_str)
        && ep_model_id != model_id
    {
        return Err(unmapped(
            "stored episode `model_id` disagrees with run manifest `model_id`",
        ));
    }

    let stored_chunks = parse_stored_chunks(&ep_row)?;
    let stored_final_digest = ep_row
        .get("final_state_digest")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored episode row missing `final_state_digest`"))?
        .to_owned();

    let kernel_name = manifest
        .get("kernel")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("stored manifest missing `kernel`"))?;

    let kernel = match kernel_name {
        "frob-fsim/referee:step_free" => {
            let design = manifest
                .get("design")
                .and_then(Tree::as_str)
                .ok_or_else(|| unmapped("stored manifest missing `design`"))?;
            if design != "g1" {
                return Err(missing_identity("run", design, "g1"));
            }
            let (h_n, h_d) = parse_fraction_pair(manifest, "h")?;
            if (h_n, h_d) != (1, TICKS_PER_SECOND) {
                return Err(bad_input(
                    "run",
                    &format!("{h_n}/{h_d}"),
                    &format!("1/{TICKS_PER_SECOND}"),
                ));
            }
            let perturbed = manifest.get("perturb_ulp").and_then(Tree::as_str) == Some("q0");
            if perturbed && !cfg!(feature = "conformance") {
                return Err(unavailable(
                    "episode",
                    "perturb_ulp=q0",
                    "a conformance-enabled build",
                ));
            }
            let dyns = new_referee_dynamics().map_err(unmapped)?;
            let model = dyns.catalog_model(CatalogRobot::G1).map_err(unmapped)?;
            let facts = dyns.describe(&model);
            let live_model_id = model_identity(&facts)?;
            if live_model_id != model_id {
                return Err(missing_identity("run", &live_model_id, &model_id));
            }
            ReplayKernel::FreeG1 {
                dyns,
                model,
                facts,
                perturbed,
            }
        }
        "frob-fsim/referee:scene" | "frob-fsim/referee:scene-flat-v2" => {
            reconstruct_scene_kernel(manifest, &model_id)?
        }
        other => {
            return Err(unavailable(
                "run",
                other,
                "frob-fsim/referee:step_free, frob-fsim/referee:scene, or frob-fsim/referee:scene-flat-v2",
            ));
        }
    };

    let backend = manifest
        .get("tier")
        .and_then(Tree::as_str)
        .unwrap_or("referee")
        .to_owned();

    Ok(ReplayOrPrepared::Prepared(Box::new(PreparedReplay {
        target,
        model_id,
        seed,
        steps,
        backend,
        kernel_name: kernel_name.to_owned(),
        foundation_pin: current_pin,
        stored_chunks,
        stored_final_digest,
        kernel,
        stack,
        ledger_path: ledger_path.to_path_buf(),
        request_key,
    })))
}

enum ReplayOutcome {
    Bitwise,
    Mismatch {
        chunk: usize,
        tick: i64,
        field: &'static str,
        expected: String,
        observed: String,
    },
    Cancelled {
        last_compared_tick: i64,
    },
}

fn check_chunk_match(
    index: usize,
    begin: i64,
    end: i64,
    observed: &str,
    stored_chunks: &[StoredChunk],
) -> Option<ReplayOutcome> {
    let Some(exp) = stored_chunks.get(index) else {
        return Some(ReplayOutcome::Mismatch {
            chunk: index,
            tick: end,
            field: "chunk_count",
            expected: "missing-chunk".to_owned(),
            observed: observed.to_owned(),
        });
    };
    if exp.index != index {
        return Some(ReplayOutcome::Mismatch {
            chunk: index,
            tick: end,
            field: "index",
            expected: format!("index={}", exp.index),
            observed: format!("index={index}"),
        });
    }
    if (exp.begin, exp.end) != (begin, end) {
        return Some(ReplayOutcome::Mismatch {
            chunk: index,
            tick: end,
            field: "tick_range",
            expected: format!("tick_range=[{},{}]", exp.begin, exp.end),
            observed: format!("tick_range=[{begin},{end}]"),
        });
    }
    if exp.state_digest != observed {
        return Some(ReplayOutcome::Mismatch {
            chunk: index,
            tick: end,
            field: "state_digest",
            expected: exp.state_digest.clone(),
            observed: observed.to_owned(),
        });
    }
    None
}

fn finish(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    prepared: PreparedReplay,
    mut after_chunk: impl FnMut(),
) -> Result<Envelope, HandlerFault> {
    let PreparedReplay {
        target,
        model_id,
        seed,
        steps,
        backend,
        kernel_name,
        foundation_pin,
        stored_chunks,
        stored_final_digest,
        kernel,
        stack,
        ledger_path,
        request_key,
    } = prepared;

    let mut ledger = m0::open(&ledger_path).map_err(unmapped)?;
    if let Some(key) = &request_key
        && let Some(stored) = ledger
            .get_committed(TableId::Meta, key.as_bytes())
            .map_err(unmapped)?
    {
        return verify_and_build_idempotent_replay(&stored, req, stack, &target);
    }

    let start_ms = m0::unix_ms();
    let trace = m0::new_trace(start_ms).map_err(unmapped)?;

    let mut compared_points = 0usize;
    let mut completed_steps = 0i64;
    let mut last_observed = String::new();
    let mut outcome = ReplayOutcome::Bitwise;

    match kernel {
        ReplayKernel::FreeG1 {
            dyns,
            model,
            facts,
            perturbed,
        } => {
            let mut state = dyns.reference_state(&model);
            #[cfg(feature = "conformance")]
            if perturbed {
                let q0 = facts
                    .layout
                    .position
                    .iter()
                    .find(|e| e.kind == frob_fsim::referee::CoordKind::RevoluteJoint)
                    .ok_or_else(|| unmapped("G1 has no revolute joint"))?
                    .index as usize;
                state.q[q0] = perturb_one_ulp(state.q[q0]);
            }
            #[cfg(not(feature = "conformance"))]
            let _ = perturbed;

            let tau = vec![0.0; facts.actuators as usize];
            for (index, (begin, end)) in chunk_ranges(steps).enumerate() {
                for _ in begin..end {
                    state = dyns
                        .step_free(&model, &state, &tau, Rational::ONE_OVER_480)
                        .map_err(unmapped)?;
                }
                completed_steps = end;
                let observed = digest::state_digest_hex(facts.links, &state.q, &state.v);
                compared_points += 1;
                last_observed = observed.clone();

                if let Some(mismatch) =
                    check_chunk_match(index, begin, end, &observed, &stored_chunks)
                {
                    outcome = mismatch;
                    break;
                }
                after_chunk();
                if cx.is_cancelled() && completed_steps < steps {
                    outcome = ReplayOutcome::Cancelled {
                        last_compared_tick: completed_steps,
                    };
                    break;
                }
            }
        }
        ReplayKernel::ContactScene {
            mut scene,
            control,
            h,
        } => {
            for (index, (begin, end)) in chunk_ranges(steps).enumerate() {
                let mut step_refusal = None;
                for tick in begin..end {
                    if let Err(r) = scene.step(&control, h) {
                        // `tick` is 0-based, so exactly `tick` steps completed before the refusal.
                        step_refusal = Some((tick, r.reason));
                        break;
                    }
                }
                if let Some((completed_before_refusal, reason)) = step_refusal {
                    completed_steps = completed_before_refusal;
                    let expected = stored_chunks
                        .get(index)
                        .map_or_else(|| "missing-chunk".to_owned(), |c| c.state_digest.clone());
                    outcome = ReplayOutcome::Mismatch {
                        chunk: index,
                        tick: completed_before_refusal + 1,
                        field: "step_refusal",
                        expected,
                        observed: format!("step refused: {reason}"),
                    };
                    break;
                }
                completed_steps = end;
                let observed = scene.state_digest();
                compared_points += 1;
                last_observed = observed.clone();

                if let Some(mismatch) =
                    check_chunk_match(index, begin, end, &observed, &stored_chunks)
                {
                    outcome = mismatch;
                    break;
                }
                after_chunk();
                if cx.is_cancelled() && completed_steps < steps {
                    outcome = ReplayOutcome::Cancelled {
                        last_compared_tick: completed_steps,
                    };
                    break;
                }
            }
        }
    }

    // Even when every replayed chunk matched, catch trailing stored chunks or a tampered
    // top-level `final_state_digest` field on the stored episode row.
    if matches!(outcome, ReplayOutcome::Bitwise) {
        if stored_chunks.len() != compared_points {
            let expected = stored_chunks
                .get(compared_points)
                .map_or_else(|| "extra-chunk".to_owned(), |c| c.state_digest.clone());
            outcome = ReplayOutcome::Mismatch {
                chunk: compared_points,
                tick: completed_steps,
                field: "chunk_count",
                expected,
                observed: "end-of-run".to_owned(),
            };
        } else if stored_final_digest != last_observed {
            outcome = ReplayOutcome::Mismatch {
                chunk: compared_points.saturating_sub(1),
                tick: completed_steps,
                field: "final_state_digest",
                expected: stored_final_digest,
                observed: last_observed,
            };
        }
    }

    let (result_value, has_findings, divergence_record) = match &outcome {
        ReplayOutcome::Bitwise => (text("Bitwise"), false, None),
        ReplayOutcome::Mismatch {
            chunk,
            tick,
            field,
            expected,
            observed,
        } => {
            let div_key = format!("sim.replay/divergence/{}/{trace}", target.episode_key);
            let div_row = object([
                ("address", text(&target.episode_key)),
                ("backend", text(&backend)),
                ("chunk", num(*chunk)),
                ("episode", text(&target.episode_key)),
                ("expected", text(expected)),
                ("foundation_pin", text(&foundation_pin)),
                ("kernel", text(&kernel_name)),
                ("mismatch_field", text(*field)),
                ("observed", text(observed)),
                ("run_id", text(&target.run_id)),
                ("stack", stack_identity_tree(&stack)),
                ("tick", num(*tick)),
                ("trace", text(trace)),
            ]);
            let val = object([
                ("status", text("Mismatch")),
                ("chunk", num(*chunk)),
                ("tick", num(*tick)),
                ("mismatch_field", text(*field)),
                ("expected", text(expected)),
                ("observed", text(observed)),
                ("divergence_record", text(&div_key)),
            ]);
            (val, true, Some((div_key, div_row)))
        }
        ReplayOutcome::Cancelled { last_compared_tick } => (
            object([
                ("status", text("Cancelled")),
                ("last_compared_tick", num(*last_compared_tick)),
            ]),
            true,
            None,
        ),
    };

    let result = object([
        ("class", text("D2")),
        ("from", num(0)),
        ("to", num(completed_steps)),
        ("start", text("tick-zero")),
        ("compared_points", num(compared_points)),
        ("result", result_value),
        ("captured", Tree::Arr(Vec::new())),
    ]);

    let end_ms = m0::unix_ms();
    let mut txn = ledger.begin().map_err(unmapped)?;
    if let Some(key) = &request_key
        && let Some(stored) = txn.get(TableId::Meta, key.as_bytes()).map_err(unmapped)?
    {
        return verify_and_build_idempotent_replay(&stored, req, stack, &target);
    }
    crate::envelope_meter::stepped(&mut txn, u64::try_from(completed_steps).unwrap_or(0))
        .map_err(unmapped)?;
    if let Some((div_key, div_row)) = divergence_record {
        let bytes = div_row.to_canonical().map_err(unmapped)?;
        txn.put(TableId::Meta, div_key.as_bytes(), bytes.as_bytes())
            .map_err(unmapped)?;
    }
    let envelope = build_replay_answer(
        &result,
        has_findings,
        seed,
        &model_id,
        target.run_digest,
        stack,
    )?;
    if let Some(key) = request_key {
        let receipt = object([
            ("episode_key", text(&target.episode_key)),
            ("has_findings", Tree::Bool(has_findings)),
            ("model_id", text(&model_id)),
            ("request_digest", text(req.digest)),
            ("result", result),
            ("run_id", text(&target.run_id)),
            ("seed", text(seed)),
            ("stack", stack_identity_tree(&stack)),
        ])
        .to_canonical()
        .map_err(unmapped)?;
        txn.put(TableId::Meta, key.as_bytes(), receipt.as_bytes())
            .map_err(unmapped)?;
    }
    let execution =
        m0::execution_row_with_stack(&target.run_id, trace, end_ms, stack).map_err(unmapped)?;
    txn.put(
        TableId::Execution,
        trace.to_string().as_bytes(),
        execution.as_bytes(),
    )
    .map_err(unmapped)?;
    txn.commit().map_err(unmapped)?;
    Ok(envelope)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};

    use frob_chronicle::m0::{self, TableId};
    use frob_core::stack::{BUILT_UNDER, StackIdentity, StackLockDigest, StackReceiptHash};

    use super::*;
    use crate::dispatch::{
        CommonArgs, Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request,
    };
    use crate::envelope::{Outcome, Schema, Tree, embedded_registry};
    use crate::handlers::handler_table;
    use crate::registry::{lookup, lookup_schema};

    fn scratch_store(tag: &str) -> (PathBuf, PathBuf) {
        let trace = m0::new_trace(m0::unix_ms()).unwrap();
        let dir = std::env::temp_dir().join(format!("frob-sim-replay-{tag}-{trace}"));
        fs::create_dir_all(&dir).unwrap();
        let store = dir.join("ledger.db");
        (dir, store)
    }

    fn sim_pipeline() -> Pipeline {
        let reg = embedded_registry().unwrap();
        let mut entries = Vec::new();
        let mut schemas = BTreeMap::new();
        for name in ["sim.run", "sim.replay"] {
            let entry = *lookup(name).unwrap();
            let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
            let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
            schemas.insert(
                name.to_owned(),
                InputSchema::compile_for(&entry, &merged, reg).unwrap(),
            );
            entries.push(entry);
        }
        Pipeline::new(entries, schemas, reg.clone())
    }

    fn dispatch_at(store: &Path) -> InProcess {
        InProcess::new(sim_pipeline(), handler_table()).with_store_path(store)
    }

    fn validate_replay_out(result: &Tree) {
        let raw = lookup_schema("frob.sim.replay.out/1").unwrap();
        Schema::compile(Tree::parse(raw.as_bytes()).unwrap())
            .unwrap()
            .validate(result)
            .unwrap();
    }

    fn run_sim(runner: &InProcess, body: &str, key: &str) -> Tree {
        let req = Request::new("sim.run", Tree::parse(body.as_bytes()).unwrap()).with_common(
            CommonArgs {
                idempotency_key: Some(key.to_owned()),
                ..Default::default()
            },
        );
        let (_, env) = runner
            .submit(&DispatchCx::new(), &req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert!(
            matches!(env.exit().code(), 0 | 2),
            "sim.run failed: {}",
            env.as_str()
        );
        env.tree().get("result").unwrap().clone()
    }

    #[test]
    fn replay_free_g1_by_run_world_and_episode_returns_bitwise_and_replays_idempotently() {
        let (_dir, store) = scratch_store("g1-free");
        let runner = dispatch_at(&store);
        // 0.6 s at 480 Hz = 288 steps = 2 chunks ([0, 256], [256, 288]).
        let run_res = run_sim(
            &runner,
            r#"{"design":"g1","tier":"referee","seconds":"0.6"}"#,
            "sr-g1",
        );
        let run_id = run_res.get("run").and_then(Tree::as_str).unwrap();

        // 1. Replay by --run + --world
        let rp1_req = Request::new(
            "sim.replay",
            object([("run", text(run_id)), ("world", num(0))]),
        )
        .with_common(CommonArgs {
            idempotency_key: Some("rp-1".to_owned()),
            ..Default::default()
        });
        let (_, env1) = runner
            .submit(&DispatchCx::new(), &rp1_req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(env1.exit().code(), 0, "{}", env1.as_str());
        let res1 = env1.tree().get("result").unwrap();
        validate_replay_out(res1);
        assert_eq!(res1.get("class").and_then(Tree::as_str), Some("D2"));
        assert_eq!(res1.get("from").and_then(Tree::as_int53), Some(0));
        assert_eq!(res1.get("to").and_then(Tree::as_int53), Some(288));
        assert_eq!(res1.get("start").and_then(Tree::as_str), Some("tick-zero"));
        assert_eq!(
            res1.get("compared_points").and_then(Tree::as_int53),
            Some(2)
        );
        assert_eq!(res1.get("result").and_then(Tree::as_str), Some("Bitwise"));

        // 2. Replay by positional episode id `<run_id>/0/0`
        let rp2_req = Request::new(
            "sim.replay",
            object([("episode", text(format!("{run_id}/0/0")))]),
        )
        .with_common(CommonArgs {
            idempotency_key: Some("rp-2".to_owned()),
            ..Default::default()
        });
        let (_, env2) = runner
            .submit(&DispatchCx::new(), &rp2_req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(env2.exit().code(), 0, "{}", env2.as_str());
        assert_eq!(
            env2.tree()
                .get("result")
                .unwrap()
                .get("result")
                .and_then(Tree::as_str),
            Some("Bitwise")
        );

        // 3. Same key + same request returns idempotent_replay: true
        let (_, cached) = runner
            .submit(&DispatchCx::new(), &rp1_req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(cached.exit().code(), 0);
        assert_eq!(
            cached.tree().get("idempotent_replay"),
            Some(&Tree::Bool(true))
        );

        // 4. Same key + different request refuses FROB-REF-803 (exit 7)
        let conflict_req = Request::new(
            "sim.replay",
            object([("episode", text(format!("{run_id}/0/0")))]),
        )
        .with_common(CommonArgs {
            idempotency_key: Some("rp-1".to_owned()),
            ..Default::default()
        });
        let (_, conflict) = runner
            .submit(&DispatchCx::new(), &conflict_req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(conflict.exit().code(), 7);
        assert_eq!(conflict.refusal_code(), Some("FROB-REF-803"));
    }

    #[test]
    fn replay_contact_scenes_quadruped_and_g1_flat_return_bitwise() {
        let (_dir, store) = scratch_store("scenes");
        let runner = dispatch_at(&store);
        for (idx, body) in [
            r#"{"design":"quadruped-12","tier":"referee","hold":"home","seconds":"0.02"}"#,
            r#"{"design":"g1","tier":"referee","scene":"flat","hold":"home","seconds":"0.02"}"#,
        ]
        .iter()
        .enumerate()
        {
            let run_res = run_sim(&runner, body, &format!("sr-scene-{idx}"));
            let run_id = run_res.get("run").and_then(Tree::as_str).unwrap();
            let req = Request::new(
                "sim.replay",
                object([("run", text(run_id)), ("world", num(0))]),
            )
            .with_common(CommonArgs {
                idempotency_key: Some(format!("rp-scene-{idx}")),
                ..Default::default()
            });
            let (_, env) = runner
                .submit(&DispatchCx::new(), &req)
                .unwrap()
                .into_parts()
                .unwrap();
            assert_eq!(env.exit().code(), 0, "scene {idx} failed: {}", env.as_str());
            let res = env.tree().get("result").unwrap();
            validate_replay_out(res);
            assert_eq!(res.get("result").and_then(Tree::as_str), Some("Bitwise"));
        }
    }

    #[test]
    fn replay_catches_chunk0_mismatch_even_when_final_digest_matches() {
        let (_dir, store) = scratch_store("chunk0-tamper");
        let runner = dispatch_at(&store);
        // 288 steps = 2 chunks ([0, 256] and [256, 288]).
        let run_res = run_sim(
            &runner,
            r#"{"design":"g1","tier":"referee","seconds":"0.6"}"#,
            "sr-tamper",
        );
        let run_id = run_res.get("run").and_then(Tree::as_str).unwrap();
        let chunks = run_res.get("chunks").and_then(Tree::as_array).unwrap();
        assert_eq!(chunks.len(), 2);
        let chunk0_digest = chunks[0]
            .get("state_digest")
            .and_then(Tree::as_str)
            .unwrap();
        let bogus = "0".repeat(64);
        assert_ne!(chunk0_digest, bogus);

        // Tamper ONLY chunk 0's state_digest; leave chunk 1 and final_state_digest untouched.
        let ep_key = m0::episode_key(run_id);
        let mut ledger = m0::open(&store).unwrap();
        let orig_bytes = ledger
            .get_committed(TableId::Episode, ep_key.as_bytes())
            .unwrap()
            .unwrap();
        let orig_str = String::from_utf8(orig_bytes).unwrap();
        let tampered = orig_str.replacen(chunk0_digest, &bogus, 1);
        assert_ne!(tampered, orig_str, "tamper must modify chunk 0 digest");
        let mut txn = ledger.begin().unwrap();
        txn.put(TableId::Episode, ep_key.as_bytes(), tampered.as_bytes())
            .unwrap();
        txn.commit().unwrap();

        let req = Request::new(
            "sim.replay",
            object([("run", text(run_id)), ("world", num(0))]),
        )
        .with_common(CommonArgs {
            idempotency_key: Some("rp-tamper".to_owned()),
            ..Default::default()
        });
        let (_, env) = runner
            .submit(&DispatchCx::new(), &req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(env.exit().code(), 2, "{}", env.as_str());
        let res = env.tree().get("result").unwrap();
        validate_replay_out(res);
        assert_eq!(res.get("compared_points").and_then(Tree::as_int53), Some(1));
        assert_eq!(res.get("to").and_then(Tree::as_int53), Some(256));
        let detail = res.get("result").unwrap();
        assert_eq!(
            detail.get("status").and_then(Tree::as_str),
            Some("Mismatch")
        );
        assert_eq!(detail.get("chunk").and_then(Tree::as_int53), Some(0));
        assert_eq!(detail.get("tick").and_then(Tree::as_int53), Some(256));
        assert_eq!(
            detail.get("expected").and_then(Tree::as_str),
            Some(bogus.as_str())
        );
        assert_eq!(
            detail.get("observed").and_then(Tree::as_str),
            Some(chunk0_digest)
        );
        let div_key = detail
            .get("divergence_record")
            .and_then(Tree::as_str)
            .unwrap();
        let ledger_after = m0::open(&store).unwrap();
        let div_bytes = ledger_after
            .get_committed(TableId::Meta, div_key.as_bytes())
            .unwrap()
            .expect("divergence record must be persisted in Meta table");
        let div_row = Tree::parse(&div_bytes).unwrap();
        assert_eq!(
            div_row.get("backend").and_then(Tree::as_str),
            Some("referee")
        );
        assert_eq!(
            div_row.get("kernel").and_then(Tree::as_str),
            Some("frob-fsim/referee:step_free")
        );
        assert_eq!(
            div_row.get("address").and_then(Tree::as_str),
            Some(ep_key.as_str())
        );
        assert_eq!(
            div_row.get("mismatch_field").and_then(Tree::as_str),
            Some("state_digest")
        );
        assert_eq!(
            ledger_after
                .get_committed(TableId::Episode, ep_key.as_bytes())
                .unwrap()
                .unwrap(),
            tampered.as_bytes(),
            "replay must never overwrite the stored episode row"
        );
    }

    #[test]
    fn replay_joint_hold_g1_flat_returns_bitwise() {
        let (_dir, store) = scratch_store("joint-hold");
        let runner = dispatch_at(&store);
        let run_res = run_sim(
            &runner,
            r#"{"design":"g1","tier":"referee","scene":"flat","hold":"left_elbow_joint=0.25,right_elbow_joint=-0.2","seconds":"0.02"}"#,
            "sr-jhold",
        );
        let run_id = run_res.get("run").and_then(Tree::as_str).unwrap();
        let req = Request::new(
            "sim.replay",
            object([("run", text(run_id)), ("world", num(0))]),
        )
        .with_common(CommonArgs {
            idempotency_key: Some("rp-jhold".to_owned()),
            ..Default::default()
        });
        let (_, env) = runner
            .submit(&DispatchCx::new(), &req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(env.exit().code(), 0, "{}", env.as_str());
        let res = env.tree().get("result").unwrap();
        validate_replay_out(res);
        assert_eq!(res.get("result").and_then(Tree::as_str), Some("Bitwise"));
    }

    /// Every profile of the registry: a run recorded under it is solved again under it, not under
    /// the default (RC2-12). A digest the registry no longer has is refused.
    #[test]
    fn replay_solves_with_the_recorded_contact_profile() {
        let (_dir, store) = scratch_store("profile");
        let runner = dispatch_at(&store);
        let registry = ContactProfiles::builtin();
        let mut digests = std::collections::BTreeSet::new();
        for row in &registry.profiles {
            let name = &row.profile.name;
            let run_res = run_sim(
                &runner,
                &format!(
                    r#"{{"design":"g1","tier":"referee","scene":"flat","hold":"home","seconds":"0.02","contact_profile":"{name}"}}"#
                ),
                &format!("sr-{name}"),
            );
            let run_id = run_res.get("run").and_then(Tree::as_str).unwrap();
            digests.insert(
                run_res
                    .get("final_state_digest")
                    .and_then(Tree::as_str)
                    .unwrap()
                    .to_owned(),
            );
            let req = Request::new(
                "sim.replay",
                object([("run", text(run_id)), ("world", num(0))]),
            )
            .with_common(CommonArgs {
                idempotency_key: Some(format!("rp-{name}")),
                ..Default::default()
            });
            let (_, env) = runner
                .submit(&DispatchCx::new(), &req)
                .unwrap()
                .into_parts()
                .unwrap();
            assert_eq!(env.exit().code(), 0, "{name}: {}", env.as_str());
            let res = env.tree().get("result").unwrap();
            validate_replay_out(res);
            assert_eq!(
                res.get("result").and_then(Tree::as_str),
                Some("Bitwise"),
                "{name}"
            );
        }
        assert!(
            digests.len() > 1,
            "at least one profile moves the robot differently, or this test shows nothing"
        );

        let (file, is_mjcf) = SceneRobot::G1.file();
        let model = object([
            ("file", text(hash_blob(file.as_bytes()))),
            ("format", text(if is_mjcf { "mjcf" } else { "urdf" })),
        ]);
        let model_id = format!("m:{}", hash_blob(model.to_canonical().unwrap().as_bytes()));
        let changed = object([
            ("design", text("g1")),
            ("h", Tree::Arr(vec![num(1), num(500)])),
            ("cone", text("elliptic")),
            (
                "contact_profile",
                object([
                    ("name", text(&registry.default)),
                    ("digest", text("0".repeat(64))),
                ]),
            ),
            ("start_digest", text("0".repeat(64))),
            ("control", Tree::Arr(Vec::new())),
        ]);
        let Err(HandlerFault::Refused { code, fields }) =
            reconstruct_scene_kernel(&changed, &model_id)
        else {
            panic!("a profile the registry does not have was not refused")
        };
        assert_eq!(code, "FROB-REF-802");
        assert!(
            fields.observed.contains(&registry.default),
            "{}",
            fields.observed
        );
    }

    #[test]
    fn replay_refuses_mismatched_servo_constants_and_names_tick_range_mismatch() {
        // 1. Mismatched servo constants refuse FROB-REF-802 naming both observed and required.
        let (file, is_mjcf) = SceneRobot::G1.file();
        let model = object([
            ("file", text(hash_blob(file.as_bytes()))),
            ("format", text(if is_mjcf { "mjcf" } else { "urdf" })),
        ]);
        let model_id = format!("m:{}", hash_blob(model.to_canonical().unwrap().as_bytes()));
        let bad_servo_manifest = object([
            ("design", text("g1")),
            ("h", Tree::Arr(vec![num(1), num(500)])),
            ("cone", text("elliptic")),
            (
                "contact_profile",
                object([("name", text("p")), ("digest", text("0".repeat(64)))]),
            ),
            ("start_digest", text("0".repeat(64))),
            (
                "servo",
                object([
                    ("full_effort_at", num("0.5")),
                    ("damping_time_s", num("0.05")),
                ]),
            ),
            ("control", Tree::Arr(Vec::new())),
        ]);
        let err = reconstruct_scene_kernel(&bad_servo_manifest, &model_id)
            .err()
            .expect("mismatched servo constants must refuse");
        match err {
            HandlerFault::Refused { code, fields } => {
                assert_eq!(code, "FROB-REF-802");
                assert!(fields.observed.contains("0.5"));
                assert!(fields.observed.contains("0.05"));
                assert!(fields.required.contains(&SERVO_FULL_EFFORT_AT.to_string()));
                assert!(fields.required.contains(&SERVO_DAMPING_TIME_S.to_string()));
            }
            other => panic!("expected FROB-REF-802, got {other:?}"),
        }

        // 2. When tick_range differs while state_digest agrees, mismatch names tick_range clearly.
        let stored = vec![StoredChunk {
            index: 0,
            begin: 0,
            end: 255,
            state_digest: "a".repeat(64),
        }];
        let mismatch = check_chunk_match(0, 0, 256, &"a".repeat(64), &stored)
            .expect("differing tick_range must report mismatch");
        match mismatch {
            ReplayOutcome::Mismatch {
                field,
                expected,
                observed,
                ..
            } => {
                assert_eq!(field, "tick_range");
                assert_ne!(expected, observed);
                assert!(expected.contains("255"));
                assert!(observed.contains("256"));
            }
            _ => panic!("expected Mismatch"),
        }
    }

    #[test]
    fn replay_catches_tampered_final_state_digest() {
        let (_dir, store) = scratch_store("final-tamper");
        let runner = dispatch_at(&store);
        let run_res = run_sim(
            &runner,
            r#"{"design":"g1","tier":"referee","seconds":"0.025"}"#,
            "sr-final",
        );
        let run_id = run_res.get("run").and_then(Tree::as_str).unwrap();
        let final_digest = run_res
            .get("final_state_digest")
            .and_then(Tree::as_str)
            .unwrap();
        let bogus = "f".repeat(64);
        assert_ne!(final_digest, bogus);

        // Tamper ONLY top-level `final_state_digest`, leaving chunk[0].state_digest intact.
        let ep_key = m0::episode_key(run_id);
        let mut ledger = m0::open(&store).unwrap();
        let orig_bytes = ledger
            .get_committed(TableId::Episode, ep_key.as_bytes())
            .unwrap()
            .unwrap();
        let needle = format!("\"final_state_digest\":\"{final_digest}\"");
        let replacement = format!("\"final_state_digest\":\"{bogus}\"");
        let orig_str = String::from_utf8(orig_bytes).unwrap();
        let tampered = orig_str.replacen(&needle, &replacement, 1);
        assert_ne!(tampered, orig_str, "tamper must modify final_state_digest");
        let mut txn = ledger.begin().unwrap();
        txn.put(TableId::Episode, ep_key.as_bytes(), tampered.as_bytes())
            .unwrap();
        txn.commit().unwrap();

        let req = Request::new(
            "sim.replay",
            object([("run", text(run_id)), ("world", num(0))]),
        )
        .with_common(CommonArgs {
            idempotency_key: Some("rp-final".to_owned()),
            ..Default::default()
        });
        let (_, env) = runner
            .submit(&DispatchCx::new(), &req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(env.exit().code(), 2, "{}", env.as_str());
        let res = env.tree().get("result").unwrap();
        validate_replay_out(res);
        let detail = res.get("result").unwrap();
        assert_eq!(
            detail.get("status").and_then(Tree::as_str),
            Some("Mismatch")
        );
        assert_eq!(
            detail.get("expected").and_then(Tree::as_str),
            Some(bogus.as_str())
        );
        assert_eq!(
            detail.get("observed").and_then(Tree::as_str),
            Some(final_digest)
        );
    }

    #[test]
    fn replay_refuses_cross_stack_890_missing_802_and_fmcw_724() {
        // 1. Missing store directory stays empty on FROB-REF-802
        let (empty_dir, empty_store) = scratch_store("missing");
        let empty_runner = dispatch_at(&empty_store);
        let missing_req = Request::new(
            "sim.replay",
            object([
                ("run", text(format!("r:{}", "0".repeat(64)))),
                ("world", num(0)),
            ]),
        )
        .with_common(CommonArgs {
            idempotency_key: Some("rp-missing".to_owned()),
            ..Default::default()
        });
        let (_, missing_env) = empty_runner
            .submit(&DispatchCx::new(), &missing_req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(missing_env.exit().code(), 3);
        assert_eq!(missing_env.refusal_code(), Some("FROB-REF-802"));
        assert!(!empty_store.exists());
        assert!(fs::read_dir(&empty_dir).unwrap().next().is_none());

        // 2. .fmcw refuses FROB-REF-724 (exit 5) before touching store
        let fmcw_req = Request::new("sim.replay", object([("episode", text("counter.fmcw"))]))
            .with_common(CommonArgs {
                idempotency_key: Some("rp-fmcw".to_owned()),
                ..Default::default()
            });
        let (_, fmcw_env) = empty_runner
            .submit(&DispatchCx::new(), &fmcw_req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(fmcw_env.exit().code(), 5);
        assert_eq!(fmcw_env.refusal_code(), Some("FROB-REF-724"));
        assert!(!empty_store.exists());

        // 3. Cross-stack episode refuses FROB-REF-890 (exit 3)
        let (_dir, store) = scratch_store("stack890");
        let runner = dispatch_at(&store);
        let run_res = run_sim(
            &runner,
            r#"{"design":"g1","tier":"referee","seconds":"0.025"}"#,
            "sr-stack",
        );
        let run_id = run_res.get("run").and_then(Tree::as_str).unwrap();
        let pipeline = sim_pipeline();
        let req = Request::new(
            "sim.replay",
            object([("run", text(run_id)), ("world", num(0))]),
        )
        .with_common(CommonArgs {
            idempotency_key: Some("rp-stack".to_owned()),
            ..Default::default()
        });
        let resolved = pipeline.prepare(&req).unwrap().unwrap();
        let other_stack = StackIdentity::new(
            StackReceiptHash::parse(&format!("sr:{}", "a".repeat(64))).unwrap(),
            StackLockDigest::parse(&format!("sl:{}", "b".repeat(64))).unwrap(),
            false,
        );
        assert_ne!(other_stack, BUILT_UNDER);
        let err = prepare_at(&resolved, &store, other_stack).err().unwrap();
        assert!(matches!(
            err,
            HandlerFault::Refused { ref code, .. } if code == "FROB-REF-890"
        ));
    }

    #[test]
    fn replay_cancel_between_chunks_reports_cancelled_not_bitwise() {
        let (_dir, store) = scratch_store("cancel");
        let runner = dispatch_at(&store);
        let run_res = run_sim(
            &runner,
            r#"{"design":"g1","tier":"referee","seconds":"0.6"}"#,
            "sr-cancel",
        );
        let run_id = run_res.get("run").and_then(Tree::as_str).unwrap();
        let pipeline = sim_pipeline();
        let req = Request::new(
            "sim.replay",
            object([("run", text(run_id)), ("world", num(0))]),
        )
        .with_common(CommonArgs {
            idempotency_key: Some("rp-cancel".to_owned()),
            ..Default::default()
        });
        let resolved = pipeline.prepare(&req).unwrap().unwrap();
        let ReplayOrPrepared::Prepared(prepared) =
            prepare_at(&resolved, &store, BUILT_UNDER).unwrap()
        else {
            panic!("expected prepared replay");
        };
        let cx = DispatchCx::new();
        let mut chunks_seen = 0usize;
        let env = finish(&cx, &resolved, *prepared, || {
            chunks_seen += 1;
            if chunks_seen == 1 {
                cx.cancel();
            }
        })
        .unwrap();
        assert_eq!(env.exit().code(), 2);
        let res = match env.outcome() {
            Outcome::Completed { result, .. } => result.tree(),
            other => panic!("expected completed cancel envelope, got {other:?}"),
        };
        validate_replay_out(res);
        assert_eq!(res.get("to").and_then(Tree::as_int53), Some(256));
        assert_eq!(res.get("compared_points").and_then(Tree::as_int53), Some(1));
        assert_eq!(
            res.get("result")
                .unwrap()
                .get("status")
                .and_then(Tree::as_str),
            Some("Cancelled")
        );
    }
}

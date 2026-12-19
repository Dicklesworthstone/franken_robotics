//! Offline, opt-in paired inference for a fixed reflection-symmetric plant.

use super::*;
use frob_weights::gauntlet::PairedReplay;
use frob_weights::project::ackermann::{PairedHead, mirror_defect};
use frob_worldmodel::backend::VehicleActionCmd;
use frob_worldmodel::controller::{GymEnvironment, GymPose, KinematicBicycleGym};
use frob_worldmodel::physics_audit::VehicleKinematics;

struct Selection<'a> {
    descriptor: Blake3,
    head: MlpHead,
    context: &'a str,
    channels: Vec<&'a str>,
    signs: Vec<f64>,
    states: Vec<[f64; 2]>,
}

impl<'a> Selection<'a> {
    fn bind(
        node: &'a Tree,
        archive: &SafeTensorsArchive,
        weight: &WeightId,
        patch: &PatchId,
    ) -> Result<Self, HandlerFault> {
        xray_fields(
            node,
            "paired_head",
            &["mode", "context", "channels", "signs", "layers", "held_out"],
        )?;
        if xray_string(node, "mode")? != "output-reynolds" {
            return Err(bad_arg("paired_head.mode", "expected output-reynolds"));
        }
        let context = xray_string(node, "context")?;
        let channels = node
            .get("channels")
            .and_then(Tree::as_array)
            .unwrap_or_default()
            .iter()
            .map(|s| s.as_str().unwrap_or_default())
            .collect();
        let signs = node
            .get("signs")
            .map(|v| tree_f64_vec(v, "signs"))
            .transpose()?
            .unwrap_or_default();
        let layers = node
            .get("layers")
            .ok_or_else(|| bad_arg("paired_head.layers", "missing action head"))?;
        // Use the same strict weight/bias naming, shapes and activations as weights.xray.
        let spec = object([(
            "head",
            object([
                ("weight_id", Tree::Str(weight.as_str().into())),
                ("layers", layers.clone()),
            ]),
        )]);
        let head = xray_head(&spec, archive, weight, 2)?
            .ok_or_else(|| bad_arg("paired_head", "missing action head"))?;
        let pairs = node
            .get("held_out")
            .and_then(Tree::as_array)
            .filter(|rows| !rows.is_empty())
            .ok_or_else(|| bad_arg("held_out", "expected held-out vehicle states"))?;
        let mut ids = BTreeSet::new();
        let mut states = Vec::with_capacity(pairs.len());
        for row in pairs {
            xray_fields(row, "held_out", &["id", "error_m", "speed_mps"])?;
            if !ids.insert(xray_string(row, "id")?.trim()) {
                return Err(bad_arg("held_out", "repeated pair ID"));
            }
            let value = |key| {
                row.get(key)
                    .and_then(Tree::as_f64)
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| bad_arg("held_out", "missing finite state"))
            };
            let error = value("error_m")?;
            let speed = value("speed_mps")?;
            if error.abs() > 1.0 || !(0.0..=12.0).contains(&speed) {
                return Err(bad_arg(
                    "held_out",
                    "straight lane requires |error_m| <= 1 and 0 <= speed_mps <= 12",
                ));
            }
            states.push([error, speed]);
        }
        let canonical = node
            .to_canonical()
            .map_err(|e| bad_arg("paired_head", &e.to_string()))?;
        let mut hasher = frob_core::id::BlobHasher::new();
        hasher.update(b"frob.wsp.ackermann/1\0");
        hasher.update(weight.as_str().as_bytes());
        hasher.update(patch.as_str().as_bytes());
        hasher.update(canonical.as_bytes());
        let descriptor = hasher.finalize();
        Ok(Self {
            descriptor,
            head,
            context,
            channels,
            signs,
            states,
        })
    }

    fn paired(&self) -> Result<PairedHead<'_>, HandlerFault> {
        PairedHead::new(&self.head, self.context, &self.channels, &self.signs)
            .map_err(weights_fault)
    }
}

pub(super) fn patch_pin(
    node: &Tree,
    archive: &SafeTensorsArchive,
    patch: &WeightPatch,
    action: &Matrix,
) -> Result<String, HandlerFault> {
    let selected = Selection::bind(node, archive, &patch.patched_weight_id, &patch.patch_id)?;
    selected.paired()?;
    if action != &ackermann_c2_group(&selected.signs[..2], &selected.signs[2..])[1].rho_out {
        return Err(bad_arg("out_signs", "must match paired_head output signs"));
    }
    Ok(selected.descriptor.to_hex())
}

// Start both arms from the same state, with no obstacles, yaw, or preferred
// side. The plant applies its own actuator saturation and friction bounds.
fn lane_error(
    [error, speed]: [f64; 2],
    [steer_rad, throttle, brake]: [f64; 3],
) -> Result<f64, HandlerFault> {
    let pose = GymPose {
        x_m: 0.,
        y_m: -error,
        yaw_rad: 0.,
        speed_mps: speed,
        t_s: 0.,
    };
    let mut gym = KinematicBicycleGym::new(
        pose,
        VehicleKinematics::zoo_ackermann(),
        1.,
        2.,
        speed,
        Vec::new(),
    )
    .map_err(|e| bad_arg("held_out", &e.to_string()))?;
    gym.step_plant(
        &VehicleActionCmd {
            steer_rad,
            throttle,
            brake,
        },
        0.1,
    )
    .map_err(|e| bad_arg("paired_head", &e.to_string()))?;
    Ok(gym.pose().y_m.powi(2))
}

pub(super) fn replay(
    spec: &Tree,
    archive: Option<&SafeTensorsArchive>,
    weight: &WeightId,
    patch: &PatchId,
    selected: Option<&str>,
) -> Result<Option<(PairedReplay, DenseLayer)>, HandlerFault> {
    if spec.get("paired_replay").is_some() {
        return Err(bad_arg(
            "paired_replay",
            "measurement is an output of weights.eval",
        ));
    }
    let (node, pin) = match (spec.get("paired_head"), spec.get("paired_head_blake3")) {
        (None, None) => return Ok(None),
        (Some(node), Some(pin)) => (
            node,
            pin.as_str()
                .ok_or_else(|| bad_arg("paired_head_blake3", "expected a digest"))?,
        ),
        _ => {
            return Err(bad_arg(
                "paired_head",
                "provide the paired head and weights.patch digest together",
            ));
        }
    };
    for field in [
        "symmetry_defect",
        "raw_defect",
        "projected_defect",
        "first_raw",
        "first_projected",
        "raw_lane_mse",
        "projected_lane_mse",
        "forward_calls",
        "plant_steps",
    ] {
        if spec.get(field).is_some() {
            return Err(bad_arg(
                field,
                "paired evaluation measures its own outcomes",
            ));
        }
    }
    let archive =
        archive.ok_or_else(|| bad_arg("weight", "paired evaluation requires a checkpoint path"))?;
    let selection = Selection::bind(node, archive, weight, patch)?;
    let head = selection.paired()?;
    if selection.descriptor.to_hex() != pin {
        return Err(weights_fault(WeightsError::DigestMismatch {
            context: "paired_head".into(),
            expected: pin.into(),
            observed: selection.descriptor.to_hex(),
        }));
    }
    // Keep the serialization probe independent, on a named, bias-verified layer.
    let layer = match selected {
        Some(key) => selection.head.layers.iter().find(|layer| layer.name == key),
        None => selection.head.layers.last(),
    }
    .ok_or_else(|| {
        bad_arg(
            "anchor_head",
            "expected a layer of the selected paired head",
        )
    })?;
    let n = selection.states.len();
    let mut actions = selection
        .states
        .iter()
        .map(|&state| head.evaluate(state).map_err(weights_fault));
    let first_actions = actions
        .next()
        .ok_or_else(|| bad_arg("held_out", "empty replay"))??;
    let mut result = PairedReplay {
        descriptor: selection.descriptor,
        first_actions,
        pairs: n,
        raw_defect: 0.,
        projected_defect: 0.,
        raw_lane_mse: 0.,
        projected_lane_mse: 0.,
    };
    for (&[error, speed], pair) in selection
        .states
        .iter()
        .zip(std::iter::once(Ok(first_actions)).chain(actions))
    {
        let actions = pair?;
        if !actions.is_projection() {
            return Err(bad_arg(
                "paired_head",
                "actions bypassed the selected projection",
            ));
        }
        let raw = mirror_defect(&actions.raw);
        let projected = mirror_defect(&actions.projected);
        if !raw.is_finite() || !projected.is_finite() {
            return Err(bad_arg("paired_head", "nonfinite action defect"));
        }
        result.raw_defect = result.raw_defect.max(raw);
        result.projected_defect = result.projected_defect.max(projected);
        for (i, lateral) in [error, -error].into_iter().enumerate() {
            result.raw_lane_mse += lane_error([lateral, speed], actions.raw[i])?;
            result.projected_lane_mse += lane_error([lateral, speed], actions.projected[i])?;
        }
    }
    result.raw_lane_mse /= (2 * n) as f64;
    result.projected_lane_mse /= (2 * n) as f64;
    Ok(Some((result, layer.clone())))
}

pub(super) fn summary(r: &PairedReplay, epsilon: f64) -> Result<Tree, HandlerFault> {
    let pair = |actions: [[f64; 3]; 2]| {
        actions
            .into_iter()
            .map(|action| {
                action
                    .into_iter()
                    .map(num_f64)
                    .collect::<Result<Vec<_>, _>>()
                    .map(Tree::Arr)
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Tree::Arr)
    };
    Ok(object([
        ("paired_head_blake3", Tree::Str(r.descriptor.to_hex())),
        ("mode", Tree::Str("output-reynolds".into())),
        ("precision", Tree::Str("f64".into())),
        ("pairs", Tree::Num(r.pairs.to_string())),
        ("forward_calls", Tree::Num((2 * r.pairs).to_string())),
        ("plant_steps", Tree::Num((4 * r.pairs).to_string())),
        ("first_raw", pair(r.first_actions.raw)?),
        ("first_projected", pair(r.first_actions.projected)?),
        ("raw_defect", num_f64(r.raw_defect)?),
        ("projected_defect", num_f64(r.projected_defect)?),
        ("eps_sym", num_f64(epsilon)?),
        ("raw_lane_mse", num_f64(r.raw_lane_mse)?),
        ("projected_lane_mse", num_f64(r.projected_lane_mse)?),
        ("accepted", Tree::Bool(r.accepted(epsilon))),
    ]))
}

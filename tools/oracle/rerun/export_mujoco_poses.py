#!/usr/bin/env python3
"""Export mass matrices and world-frame stance-site Jacobians for contact_conditioning.py.

Run: python export_mujoco_poses.py model.xml survey.json new-directory
Then: python contact_conditioning.py new-directory/pose-*.json

Example survey for a one-coordinate model with a site named "toe":
{"robot":"slider","seed":4,"impedance":"default","stiffness_N_per_m":{"toe":[100,100,200]},
 "poses":[{"pose":0,"qpos":[0.2],"stance":["toe"]}]}

Supply either qpos in native coordinate order or a named model keyframe for
each pose. A stance name normally identifies an MJCF site. To use a material
point instead, set e.g. "stance_points":{"toe":{"geom":"foot_collision",
"xyz_local_m":[0,0,-0.02]}} in the survey. A "body" name also works. The
offset is in metres in the named geom or body frame, and rotates with it.
The seed identifies the supplied pose sample. Each stance point contributes three
translational rows in world XYZ order. D is explicitly supplied diagnostic
stiffness in N/m; it is independent of MuJoCo's regularized contact solver.
The program uses the pinned external engine and records observations under
its native digest. It does not make a referee or pilot reproduction claim.

To solve for static loads, add "vertical_force_caps_N" (a name-to-newton
map) to the survey and pass --static-support. The go2_home.json example has
illustrative 80 N caps. With SciPy installed, each exported pose includes a static_support
result. The calculation holds the pose at zero speed and balances gravity and
model passive loads with bounded motors and nonnegative reactions directed
along world +Z at the selected material points. Each point is assumed to rest
on its own horizontal support. No reaction from friction, joint stops or
additional contacts is credited. Peak utilization minimizes the largest
fraction of a foot or motor limit. Capacities are supplied model assumptions.
To require a common floor, pass --support-plane-z METRES. Each selected foot
must be within one micrometre of that world Z before it can carry a load.

Use --payload-at-site NAME to maximize the additional point mass carried at
an MJCF site under model gravity. This also runs the unloaded support check.
From the repository root, with the pinned Menagerie Go2 checkout:
  python tools/oracle/rerun/export_mujoco_poses.py ../menagerie/unitree_go2/go2.xml \
    tools/oracle/rerun/examples/go2_home.json /tmp/go2-loaded --payload-at-site imu
See static_support.payload_capacity in the output. The result gives the loaded
foot forces, motor commands and a numerical upper bound at the same pose.

For a horizontal push at a named site, supply per-pad "friction_coefficients"
in the survey and use --hold-at-site NAME --hold-direction X Y (world axes).
Example: append --hold-at-site imu --hold-direction 1 0 to the Go2 pose export.
The standalone horizontal_holding_capacity result checks a zero-load stance
with friction, then brackets the load. Its lower endpoint has a motor and
contact witness inside every circular Coulomb cone. Its numerical upper
bound applies to the circles themselves. Pads have world +Z normals and
provide point forces only; no slope, rolling resistance or torsional moment
is included. Payload and horizontal-load queries each start with the bare model.
"""

import argparse
import hashlib
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "mujoco-c-f64"))
from engine_pin import verify_engine


def vector(values, size, name):
    if not isinstance(values, list) or len(values) != size or any(type(x) not in (float, int) for x in values):
        raise ValueError(f"{name} must contain {size} numbers")
    array = np.asarray(values, dtype=np.float64)
    if not np.isfinite(array).all():
        raise ValueError(f"{name} must be finite")
    return array


def export(model_path, survey_path, output, *, static_support=False, payload_site=None, support_plane_z=None,
           hold_site=None, hold_direction=None):
    import mujoco

    version, digest = verify_engine(mujoco)
    if output.exists():
        raise ValueError("output directory already exists")
    survey_bytes = survey_path.read_bytes()
    survey = json.loads(survey_bytes)
    robot, seed, impedance = (survey[k] for k in ("robot", "seed", "impedance"))
    if not isinstance(robot, str) or not robot.strip() or type(seed) is not int or seed < 0:
        raise ValueError("robot and nonnegative integer seed required")
    if impedance not in ("default", "near-rigid"):
        raise ValueError("impedance must be default or near-rigid")
    if not isinstance(survey["poses"], list) or not survey["poses"]:
        raise ValueError("expected at least one sampled pose")

    # The compiled digest covers included XML and assets loaded by the engine.
    model = mujoco.MjModel.from_xml_path(str(model_path))
    if not model.nv:
        raise ValueError("model has no velocity coordinates")
    binary = np.zeros(mujoco.mj_sizeModel(model), dtype=np.uint8)
    mujoco.mj_saveModel(model, buffer=binary)
    model_digest = hashlib.sha256(binary).hexdigest()
    del binary
    data = mujoco.MjData(model)
    frames, stiffness, material = {}, {}, {}
    profile = survey["stiffness_N_per_m"]
    if not isinstance(profile, dict) or not profile:
        raise ValueError("a nonempty map of site stiffnesses is required")
    if (hold_site is None) != (hold_direction is None):
        raise ValueError("supply both a holding site and a horizontal holding direction")
    if hold_site is not None:
        from horizontal_holding import holding_capacity

        coefficients = survey.get("friction_coefficients")
        if not isinstance(coefficients, dict) or set(coefficients) != set(profile):
            raise ValueError("friction_coefficients must have the same stance names as stiffness_N_per_m")
        if any(type(value) not in (int, float) or not np.isfinite(float(value)) or value < 0
               for value in coefficients.values()):
            raise ValueError("friction coefficients must be finite and nonnegative")
    static_support = static_support or payload_site is not None or support_plane_z is not None
    if static_support or hold_site is not None:
        from static_support import solve_static_support

        if support_plane_z is not None and not np.isfinite(support_plane_z):
            raise ValueError("support plane height must be finite")
        caps = survey.get("vertical_force_caps_N")
        if not isinstance(caps, dict) or set(caps) != set(profile):
            raise ValueError("vertical_force_caps_N must have the same stance names as stiffness_N_per_m")
        if any(type(value) not in (int, float) or not np.isfinite(float(value)) or value < 0
               for value in caps.values()):
            raise ValueError("vertical force capacities must be finite nonnegative numbers in newtons")
    points = survey.get("stance_points", {})
    if not isinstance(points, dict) or not points.keys() <= profile.keys():
        raise ValueError("material stance points must have stiffness entries")
    for name, values in profile.items():
        if name in points:
            point = points[name]
            if not isinstance(point, dict) or set(point) not in ({"geom", "xyz_local_m"}, {"body", "xyz_local_m"}):
                raise ValueError("stance point needs a geom or body and xyz_local_m")
            kind = "geom" if "geom" in point else "body"
            ref = point[kind]
            if not isinstance(ref, str) or not ref:
                raise ValueError("material frame name must be a nonempty string")
            offset = vector(point["xyz_local_m"], 3, "local frame offset")
            material[name] = {kind: ref, "xyz_local_m": offset.tolist()}
        else:
            kind, ref, offset = "site", name, None
        obj_type = {"site": mujoco.mjtObj.mjOBJ_SITE, "geom": mujoco.mjtObj.mjOBJ_GEOM,
                    "body": mujoco.mjtObj.mjOBJ_BODY}[kind]
        frame = mujoco.mj_name2id(model, obj_type, ref)
        if frame < 0:
            raise ValueError(f"unknown stance {kind} {ref!r}")
        diagonal = vector(values, 3, "site stiffness")
        if (diagonal < 0).any():
            raise ValueError("negative site stiffness")
        frames[name] = kind, frame, offset
        stiffness[name] = diagonal.tolist()
    # Moving a material point changes J even when every entry of D is identical.
    profile_data = {"stiffness_N_per_m": stiffness, "stance_points": material} if material else stiffness
    profile_bytes = json.dumps(profile_data, sort_keys=True, separators=(",", ":")).encode()
    header = dict(robot=robot, seed=seed, impedance=impedance, model_digest=model_digest,
                  source=f"mujoco-c-f64@{digest}", engine_version=version,
                  stiffness_profile_sha256=hashlib.sha256(profile_bytes).hexdigest(),
                  survey_sha256=hashlib.sha256(survey_bytes).hexdigest())
    seen = set()
    # Publish a complete new directory only after all poses have succeeded.
    with TemporaryDirectory(dir=output.parent) as temp:
        staging = Path(temp) / "poses"
        staging.mkdir()
        for pose in survey["poses"]:
            index = pose["pose"]
            if type(index) is not int or index < 0 or index in seen:
                raise ValueError("pose indices must be unique nonnegative integers")
            seen.add(index)
            stance = pose["stance"]
            if (not isinstance(stance, list) or not stance
                    or any(not isinstance(name, str) or name not in frames for name in stance)
                    or len(set(stance)) != len(stance)):
                raise ValueError("stance must list distinct sites with declared stiffness")
            if ("keyframe" in pose) == ("qpos" in pose):
                raise ValueError("pose requires exactly one of qpos or keyframe")
            if "keyframe" in pose:
                key = pose["keyframe"]
                if not isinstance(key, str) or not key:
                    raise ValueError("keyframe must be a nonempty name")
                key_id = mujoco.mj_name2id(model, mujoco.mjtObj.mjOBJ_KEY, key)
                if key_id < 0:
                    raise ValueError(f"unknown keyframe {key!r}")
                mujoco.mj_resetDataKeyframe(model, data, key_id)
                qpos = data.qpos.copy()
            else:
                mujoco.mj_resetData(model, data)
                qpos = vector(pose["qpos"], model.nq, "qpos")
            normalized = qpos.copy()
            mujoco.mj_normalizeQuat(model, normalized)
            if not np.allclose(qpos, normalized, rtol=0, atol=1e-10):
                raise ValueError("qpos must contain unit quaternions")
            data.qpos[:] = normalized
            mujoco.mj_fwdPosition(model, data)
            mass = np.empty((model.nv, model.nv))
            mujoco.mj_fullM(model, mass, data.qM)
            jacobian = np.empty((3 * len(stance), model.nv))
            positions = []
            bodies = []
            for i, name in enumerate(stance):
                kind, frame, offset = frames[name]
                rows = jacobian[3*i:3*i+3]
                if kind == "site":
                    position = data.site_xpos[frame]
                    body = model.site_bodyid[frame]
                    mujoco.mj_jacSite(model, data, rows, None, frame)
                else:
                    if kind == "geom":
                        origin, rotation = data.geom_xpos[frame], data.geom_xmat[frame]
                        body = model.geom_bodyid[frame]
                    else:
                        origin, rotation, body = data.xpos[frame], data.xmat[frame], frame
                    position = origin + rotation.reshape(3, 3) @ offset
                    mujoco.mj_jac(model, data, rows, None, position, body)
                positions.append(position.tolist())
                bodies.append(body)
            record = dict(header, pose=index, qpos=normalized.tolist(), stance=stance,
                          stance_world_m=positions, M=mass.tolist(), J=jacobian.tolist(),
                          D=[k for name in stance for k in stiffness[name]])
            if static_support:
                if support_plane_z is not None:
                    for name, point in zip(stance, positions):
                        if abs(point[2] - support_plane_z) > 1e-6:
                            raise ValueError(f"pose {index}: {name} at z={point[2]} m misses the support plane")
                record["static_support"] = solve_static_support(
                    mujoco, model, data, stance, caps, positions, bodies, jacobian, payload_site)
                if support_plane_z is not None:
                    record["static_support"].update(support_plane_z_m=support_plane_z, plane_tolerance_m=1e-6)
            if hold_site is not None:
                holding = holding_capacity(mujoco, model, data, stance, caps, positions, bodies, jacobian,
                                           hold_site, hold_direction, coefficients)
                if support_plane_z is not None:
                    holding.update(support_plane_z_m=support_plane_z, plane_tolerance_m=1e-6)
                record["horizontal_holding_capacity"] = holding
            if material:
                record["stance_points"] = material
            if "keyframe" in pose:
                record["keyframe"] = pose["keyframe"]
            (staging / f"pose-{index}.json").write_text(
                json.dumps(record, allow_nan=False, separators=(",", ":"), sort_keys=True) + "\n",
                encoding="utf-8",
            )
        staging.rename(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("model", type=Path)
    parser.add_argument("survey", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--static-support", action="store_true", help="solve for vertical foot loads and motor controls")
    parser.add_argument("--payload-at-site", metavar="NAME", help="maximize static payload mass at a named MJCF site")
    parser.add_argument("--support-plane-z", type=float, metavar="METRES", help="require all supports at this world Z")
    parser.add_argument("--hold-at-site", metavar="NAME", help="apply a horizontal holding load at an MJCF site")
    parser.add_argument("--hold-direction", type=float, nargs=2, metavar=("X", "Y"), help="horizontal load direction")
    args = parser.parse_args()
    try:
        export(args.model, args.survey, args.output, static_support=args.static_support,
               payload_site=args.payload_at_site, support_plane_z=args.support_plane_z,
               hold_site=args.hold_at_site, hold_direction=args.hold_direction)
    except (ImportError, KeyError, TypeError, ValueError, OverflowError, OSError) as exc:
        parser.exit(2, f"MuJoCo pose export: {exc}\n")


if __name__ == "__main__":
    main()

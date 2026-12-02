#!/usr/bin/env python3
"""Export mass matrices and world-frame stance-site Jacobians for contact_conditioning.py.

Run: python export_mujoco_poses.py model.xml survey.json new-directory
Then: python contact_conditioning.py new-directory/pose-*.json

Example survey for a one-coordinate model with a site named "toe":
{"robot":"slider","seed":4,"impedance":"default","stiffness_N_per_m":{"toe":[100,100,200]},
 "poses":[{"pose":0,"qpos":[0.2],"stance":["toe"]}]}

qpos is the full MuJoCo position vector in native coordinate order. The seed
identifies the supplied pose sample. Each stance site contributes three
translational rows in world XYZ order. D is explicitly supplied diagnostic
stiffness in N/m; it is independent of MuJoCo's regularized contact solver.
The program uses the pinned external engine and records observations under
its native digest. It does not make a referee or pilot reproduction claim.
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


def export(model_path, survey_path, output):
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
    site_ids, stiffness = {}, {}
    profile = survey["stiffness_N_per_m"]
    if not isinstance(profile, dict) or not profile:
        raise ValueError("a nonempty map of site stiffnesses is required")
    for name, values in profile.items():
        site = mujoco.mj_name2id(model, mujoco.mjtObj.mjOBJ_SITE, name)
        if site < 0:
            raise ValueError(f"unknown stance site {name!r}")
        diagonal = vector(values, 3, "site stiffness")
        if (diagonal < 0).any():
            raise ValueError("negative site stiffness")
        site_ids[name] = site
        stiffness[name] = diagonal.tolist()
    profile_bytes = json.dumps(stiffness, sort_keys=True, separators=(",", ":")).encode()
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
                    or any(not isinstance(name, str) or name not in site_ids for name in stance)
                    or len(set(stance)) != len(stance)):
                raise ValueError("stance must list distinct sites with declared stiffness")
            qpos = vector(pose["qpos"], model.nq, "qpos")
            normalized = qpos.copy()
            mujoco.mj_normalizeQuat(model, normalized)
            if not np.allclose(qpos, normalized, rtol=0, atol=1e-10):
                raise ValueError("qpos must contain unit quaternions")
            mujoco.mj_resetData(model, data)
            data.qpos[:] = normalized
            mujoco.mj_fwdPosition(model, data)
            mass = np.empty((model.nv, model.nv))
            mujoco.mj_fullM(model, mass, data.qM)
            jacobian = np.empty((3 * len(stance), model.nv))
            for i, name in enumerate(stance):
                mujoco.mj_jacSite(model, data, jacobian[3*i:3*i+3], None, site_ids[name])
            record = dict(header, pose=index, qpos=normalized.tolist(), stance=stance,
                          M=mass.tolist(), J=jacobian.tolist(),
                          D=[k for name in stance for k in stiffness[name]])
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
    args = parser.parse_args()
    try:
        export(args.model, args.survey, args.output)
    except (ImportError, KeyError, TypeError, ValueError, OverflowError, OSError) as exc:
        parser.exit(2, f"MuJoCo pose export: {exc}\n")


if __name__ == "__main__":
    main()

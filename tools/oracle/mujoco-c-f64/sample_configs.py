#!/usr/bin/env python3
"""Draw a reproducible table of generalized positions, velocities and forces."""
import math
import random

import mujoco
import numpy as np

from common import MAX_BYTES, checked_version, digest, line, load_robot, model_key, new_file, parser, run


def bound_vector(values, nv, name):
    bounds = np.asarray(values, dtype="<f8")
    if len(bounds) == 1:
        bounds = np.repeat(bounds, nv)
    if len(bounds) != nv or not np.all(np.isfinite(bounds) & (bounds >= 0)):
        raise ValueError(f"{name} must contain one or nv finite nonnegative bounds")
    return bounds


def unit_axis(rng):
    z = rng.uniform(-1, 1)
    az = rng.random() * math.tau
    r = math.sqrt(max(0.0, 1 - z*z))
    return np.array([r * math.cos(az), r * math.sin(az), z])


def orientation(rng, limit):
    if limit is None:
        # Shoemake's uniform distribution on SO(3), returned in MuJoCo wxyz order.
        u, a, b = rng.random(), math.tau * rng.random(), math.tau * rng.random()
        return [math.sqrt(u) * math.cos(b), math.sqrt(1-u) * math.sin(a),
                math.sqrt(1-u) * math.cos(a), math.sqrt(u) * math.sin(b)]
    axis = unit_axis(rng)
    half = rng.uniform(0, limit) / 2
    return [math.cos(half), *(axis * math.sin(half))]


def sample(model, count, seed, velocity, force):
    width = model.nq + 2 * model.nv
    if count < 1 or not 0 < width * count * 8 <= MAX_BYTES:
        raise ValueError("sample table exceeds bounds")
    result = np.empty((count, width), dtype="<f8")
    rng = random.Random(seed)
    for state in result:
        q = state[:model.nq]
        q[:] = model.qpos0
        for j in range(model.njnt):
            start, kind = model.jnt_qposadr[j], model.jnt_type[j]
            if kind == mujoco.mjtJoint.mjJNT_FREE:
                q[start+3:start+7] = orientation(rng, None)
            elif kind == mujoco.mjtJoint.mjJNT_BALL:
                q[start:start+4] = orientation(rng, model.jnt_range[j, 1] if model.jnt_limited[j] else None)
            elif model.jnt_limited[j]:
                q[start] = rng.uniform(*model.jnt_range[j])
            elif kind == mujoco.mjtJoint.mjJNT_HINGE:
                q[start] += rng.uniform(-math.pi, math.pi)
            # Unbounded translations remain at the model's reference position.
        state[model.nq:model.nq+model.nv] = [rng.uniform(-b, b) for b in velocity]
        state[model.nq+model.nv:] = [rng.uniform(-b, b) for b in force]
    return result


def main():
    p = parser(__doc__)
    p.add_argument("--count", type=int, default=10000)
    p.add_argument("--seed", type=int, required=True)
    p.add_argument("--velocity-limit", type=float, nargs="+", default=[0.0], help="Absolute bound in each velocity coordinate")
    p.add_argument("--force-limit", type=float, nargs="+", default=[0.0], help="Absolute bound on each generalized applied force")
    args = p.parse_args()
    checked_version(args.pin)
    model, row, _ = load_robot(args)
    velocity = bound_vector(args.velocity_limit, model.nv, "velocity-limit")
    force = bound_vector(args.force_limit, model.nv, "force-limit")
    states = sample(model, args.count, args.seed, velocity, force)
    payload = memoryview(states).cast("B")
    meta = {"schema": "frob.oracle.configs/1", "model": model_key(row), "seed": args.seed,
            "rng": "MT19937/Python-random", "nq": model.nq, "nv": model.nv, "count": args.count,
            "velocity_limits": velocity.tolist(), "force_limits": force.tolist(), "data_sha256": digest(payload)}
    with new_file(args.out) as f:
        f.write(line(meta))
        f.write(payload)
    print(meta["data_sha256"])


if __name__ == "__main__":
    run(main)

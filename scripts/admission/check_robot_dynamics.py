#!/usr/bin/env python3
"""Cross-check frozen FK and contact-free FD captures by independent Newton–Euler mechanics.

Run with the registered MuJoCo Python package. Only model loading uses that
package; no native pose, Jacobian, mass matrix, or dynamics routines supply
the reference values. This diagnostic does not admit an oracle or a product.
"""

import argparse
import json
from pathlib import Path
import subprocess
import sys

import mujoco
import numpy as np


ORACLE = Path(__file__).resolve().parents[2] / "tools/oracle/mujoco-c-f64"
sys.path.insert(0, str(ORACLE))
from common import MAX_BYTES, MODELS, compiled_model_inventory, digest, load_robot, load_states
from engine_pin import verify_engine
from capture_fd import layout as fd_layout
from capture_fk import layout as fk_layout


def multiply(a, b):
    """Hamilton product, wxyz, broadcasting over recordings."""
    w, x = a[..., :1], a[..., 1:]
    s, y = b[..., :1], b[..., 1:]
    return np.concatenate((w*s - (x*y).sum(axis=-1, keepdims=True),
                           w*y + s*x + np.cross(x, y)), axis=-1)


def rotate(q, vector):
    cross = 2 * np.cross(q[..., 1:], vector)
    return vector + q[..., :1]*cross + np.cross(q[..., 1:], cross)


def unrotate(q, vector):
    return rotate(q * [1, -1, -1, -1], vector)


def transport(offset, omega, alpha):
    """Acceleration of an offset fixed in a rotating frame, relative to its origin."""
    return np.cross(alpha, offset) + np.cross(omega, np.cross(omega, offset))


def check_model(model):
    # With constraints and actuation disabled, a tendon transmits load only
    # through its own passive spring/damper on the pinned 3.2.7 release.
    if np.any(model.tendon_stiffness) or np.any(model.tendon_damping):
        raise ValueError("independent rigid-link check excludes tendon spring or damping forces")
    if np.any(model.body_gravcomp) and np.any(model.jnt_actgravcomp):
        raise ValueError("independent rigid-link check excludes actuator-routed gravity compensation")
    if (model.nplugin or model.nflex or np.any(model.body_mocapid >= 0)
            or model.opt.density or model.opt.viscosity):
        raise ValueError("independent rigid-link check excludes plugins, flex, mocap and fluid forces")
    for j, kind in enumerate(model.jnt_type):
        if kind in (mujoco.mjtJoint.mjJNT_FREE, mujoco.mjtJoint.mjJNT_BALL) and model.jnt_stiffness[j]:
            raise ValueError("independent rigid-link check excludes quaternion joint springs")


def project_mass(model, pos, rot, axes, origins, mass_matrix):
    """Sum kinetic-energy Hessians of links and joint rotors in velocity coordinates."""
    mass_matrix[:] = np.diag(model.dof_armature)
    for b in range(1, model.nbody):
        com = pos[b] + rotate(rot[b], model.body_ipos[b])
        linear = np.zeros((len(com), model.nv, 3))
        angular = np.zeros_like(linear)
        # Each ancestor joint contributes its motion at the mass centre of b.
        ancestor = b
        while ancestor:
            first = model.body_jntadr[ancestor]
            for j in range(first, first + model.body_jntnum[ancestor]):
                vi, kind = model.jnt_dofadr[j], model.jnt_type[j]
                if kind == mujoco.mjtJoint.mjJNT_SLIDE:
                    linear[:, vi] = axes[j]
                    continue
                if kind == mujoco.mjtJoint.mjJNT_HINGE:
                    directions = axes[j][:, None, :]
                else:
                    if kind == mujoco.mjtJoint.mjJNT_FREE:
                        linear[:, vi:vi+3] = np.eye(3)
                        vi += 3
                    directions = rotate(axes[j][:, None, :], np.eye(3))
                columns = slice(vi, vi + directions.shape[1])
                angular[:, columns] = directions
                linear[:, columns] = np.cross(directions, (com - origins[j])[:, None, :])
            ancestor = model.body_parentid[ancestor]
        inertia_frame = multiply(rot[b], model.body_iquat[b])
        principal = unrotate(inertia_frame[:, None, :], angular)
        mass_matrix += (model.body_mass[b] * (linear @ linear.transpose(0, 2, 1))
                        + (principal * model.body_inertia[b]) @ principal.transpose(0, 2, 1))


def reconstruct(model, q, v, accel, *, mass_matrix=None):
    """Body poses and generalized force for supplied accelerations, in native coordinates."""
    count = len(q)
    pos = np.zeros((model.nbody, count, 3))
    rot = np.zeros((model.nbody, count, 4))
    rot[0, :, 0] = 1
    omega = np.zeros_like(pos)
    alpha = np.zeros_like(pos)
    linear_acc = np.zeros_like(pos)
    force = np.zeros_like(pos)
    moment = np.zeros_like(pos)
    # Axes and origins must be saved per joint for bodies with multiple joints.
    axes = {}
    origins = {}
    flags = model.opt.disableflags
    gravity = np.zeros(3) if flags & int(mujoco.mjtDisableBit.mjDSBL_GRAVITY) else model.opt.gravity
    passive = not flags & int(mujoco.mjtDisableBit.mjDSBL_PASSIVE)
    torque = model.dof_armature * accel
    if passive:
        torque += model.dof_damping * v

    for b in range(1, model.nbody):
        parent = model.body_parentid[b]
        r = rotate(rot[parent], model.body_pos[b])
        p = pos[parent] + r
        orientation = multiply(rot[parent], model.body_quat[b])
        w, dw = omega[parent], alpha[parent]
        a = linear_acc[parent] + transport(r, w, dw)
        for j in range(model.body_jntadr[b], model.body_jntadr[b] + model.body_jntnum[b]):
            qi, vi = model.jnt_qposadr[j], model.jnt_dofadr[j]
            kind = model.jnt_type[j]
            if kind == mujoco.mjtJoint.mjJNT_FREE:
                p, orientation = q[:, qi:qi+3], q[:, qi+3:qi+7]
                w = rotate(orientation, v[:, vi+3:vi+6])
                dw = rotate(orientation, accel[:, vi+3:vi+6])
                a = accel[:, vi:vi+3]
                axes[j], origins[j] = orientation, p
                continue

            if kind in (mujoco.mjtJoint.mjJNT_SLIDE, mujoco.mjtJoint.mjJNT_HINGE):
                axis = rotate(orientation, model.jnt_axis[j])
                axes[j] = axis
                displacement = (q[:, qi] - model.qpos0[qi])[:, None]
                if passive:
                    torque[:, vi] += model.jnt_stiffness[j] * (q[:, qi] - model.qpos_spring[qi])
                if kind == mujoco.mjtJoint.mjJNT_SLIDE:
                    r = axis * displacement
                    a = a + transport(r, w, dw) + axis * accel[:, vi:vi+1] + 2*np.cross(w, axis*v[:, vi:vi+1])
                    p = p + r
                    continue
                half = displacement / 2
                turn = np.concatenate((np.cos(half), np.sin(half)*model.jnt_axis[j]), axis=1)
                spin, angular_acc = axis*v[:, vi:vi+1], axis*accel[:, vi:vi+1]
            else:  # A ball joint's three velocity coordinates turn with the joint.
                turn = q[:, qi:qi+4]

            r = rotate(orientation, model.jnt_pos[j])
            pivot = p + r
            pivot_accel = a + transport(r, w, dw)
            orientation = multiply(orientation, turn)
            origins[j] = pivot
            if kind == mujoco.mjtJoint.mjJNT_BALL:
                axes[j] = orientation
                spin = rotate(orientation, v[:, vi:vi+3])
                angular_acc = rotate(orientation, accel[:, vi:vi+3])
            dw = dw + angular_acc + np.cross(w, spin)
            w = w + spin
            r = rotate(orientation, model.jnt_pos[j])
            p, a = pivot - r, pivot_accel - transport(r, w, dw)

        pos[b], rot[b], omega[b], alpha[b], linear_acc[b] = p, orientation, w, dw, a
        r = rotate(orientation, model.body_ipos[b])
        # MuJoCo's passive compensation applies a force opposite gravity at
        # this body's centre of mass. It also changes the loads at ancestor joints.
        effective_gravity = (1 - model.body_gravcomp[b])*gravity if passive else gravity
        force[b] = model.body_mass[b] * (a + transport(r, w, dw) - effective_gravity)
        inertia_frame = multiply(orientation, model.body_iquat[b])
        inertia = model.body_inertia[b]
        angular_momentum = rotate(inertia_frame, inertia * unrotate(inertia_frame, w))
        moment[b] = (np.cross(r, force[b]) + np.cross(w, angular_momentum)
                     + rotate(inertia_frame, inertia * unrotate(inertia_frame, dw)))

    if mass_matrix is not None:
        project_mass(model, pos, rot, axes, origins, mass_matrix)

    # Gather descendant wrenches, shifting each moment to the joint or parent origin.
    for b in reversed(range(1, model.nbody)):
        for j in range(model.body_jntadr[b], model.body_jntadr[b] + model.body_jntnum[b]):
            kind, vi = model.jnt_type[j], model.jnt_dofadr[j]
            if kind == mujoco.mjtJoint.mjJNT_SLIDE:
                torque[:, vi] += (axes[j] * force[b]).sum(axis=1)
                continue
            at_pivot = moment[b] + np.cross(pos[b] - origins[j], force[b])
            if kind == mujoco.mjtJoint.mjJNT_HINGE:
                torque[:, vi] += (axes[j] * at_pivot).sum(axis=1)
            elif kind == mujoco.mjtJoint.mjJNT_BALL:
                torque[:, vi:vi+3] += unrotate(axes[j], at_pivot)
            else:
                torque[:, vi:vi+3] += force[b]
                torque[:, vi+3:vi+6] += unrotate(axes[j], at_pivot)
        parent = model.body_parentid[b]
        moment[parent] += moment[b] + np.cross(pos[b] - pos[parent], force[b])
        force[parent] += force[b]
    return pos[1:].transpose(1, 0, 2), rot[1:].transpose(1, 0, 2), torque


def read_capture(path, kind, model, row, model_digest, config_digest, count, version, binary_digest):
    width = 7*(model.nbody-1) if kind == "fk" else model.nv
    size = count * width * 8
    if not 0 < size <= MAX_BYTES:
        raise ValueError(f"{kind} capture exceeds bounds")
    with path.open("rb") as f:
        line = f.readline(1024*1024 + 1)
        if len(line) > 1024*1024 or not line.endswith(b"\n"):
            raise ValueError(f"invalid {kind} header")
        head = json.loads(line)
        if not isinstance(head, dict):
            raise ValueError(f"invalid {kind} header: expected JSON object")
        payload = f.read(size + 1)
    expected = dict(schema="frob.oracle.fixture/1", kind="oracle", oracle="mujoco-c-f64",
                    pin=version, native_sha256=binary_digest, fixture_kind=kind, robot=row["name"],
                    model_commit=row["commit"], count=count, units="SI")
    for key, value in expected.items():
        actual = head.get(key)
        if isinstance(actual, bool) != isinstance(value, bool) or actual != value:
            raise ValueError(f"{kind} capture has inconsistent {key}")
    layout, conventions = (fk_layout if kind == "fk" else fd_layout)(model)
    if head.get("layout") != layout or head.get("conventions") != conventions:
        raise ValueError(f"{kind} layout or conventions differ from this model")
    if "compiled_model" in head and head["compiled_model"] != compiled_model_inventory(model):
        raise ValueError(f"{kind} compiled body inventory differs from this model")
    if [item["sha256"] for item in head["inputs"]] != [model_digest, config_digest]:
        raise ValueError(f"{kind} capture belongs to different inputs")
    if len(payload) != size or head["data_sha256"] != digest(payload):
        raise ValueError(f"{kind} payload length or digest mismatch")
    values = np.frombuffer(payload, dtype="<f8").reshape(count, width)
    if not np.isfinite(values).all():
        raise ValueError(f"nonfinite {kind} capture")
    return values


def compare(model, states, fk, fd):
    check_model(model)
    poses = fk.reshape(len(states), model.nbody-1, 7)
    maxima = {}
    limits = {"position_m": 1e-9, "orientation_rad": 1e-9, "quaternion_norm": 1e-12,
              "generalized_force_scaled": 1e-9, "acceleration_scaled": 1e-9}
    # Cap the dense mass block at 16 MiB even for larger mechanisms.
    chunk = max(1, min(256, 2**21 // (model.nv * model.nv)))
    failing_states = {key: 0 for key in limits}
    for start in range(0, len(states), chunk):
        stop = min(len(states), start + chunk)
        q, v, applied = np.split(states[start:stop], [model.nq, model.nq + model.nv], axis=1)
        mass = np.empty((len(q), model.nv, model.nv))
        pos, rot, bias = reconstruct(model, q, v, np.zeros_like(v), mass_matrix=mass)
        # Predict acceleration from the frozen state and applied force alone.
        predicted = np.linalg.solve(mass, (applied-bias)[..., None])[..., 0]
        recorded = fd[start:stop]
        required = reconstruct(model, q, v, recorded)[2]
        captured = poses[start:stop]
        quat = captured[:, :, 3:]
        # q and -q describe the same rotation. The chord is well-conditioned at zero.
        chord = np.minimum(np.linalg.norm(rot-quat, axis=2), np.linalg.norm(rot+quat, axis=2))
        errors = {
            "position_m": np.linalg.norm(pos - captured[:, :, :3], axis=2),
            "orientation_rad": 4*np.arcsin(np.minimum(1, chord / 2)),
            "quaternion_norm": np.abs(np.linalg.norm(quat, axis=2) - 1),
            "generalized_force_scaled": np.abs(required-applied) / np.maximum(1, np.abs(applied)),
            "acceleration_scaled": np.abs(recorded-predicted) / np.maximum(1, np.abs(recorded)),
        }
        for key, err in errors.items():
            if not np.isfinite(err).all():
                raise ValueError(f"nonfinite {key} in independent calculation")
            failing_states[key] += int(np.count_nonzero(np.any(err > limits[key], axis=1)))
            i, k = np.unravel_index(np.argmax(err), err.shape)
            value = float(err[i, k])
            if key not in maxima or value > maxima[key]["error"]:
                location = {"dof": int(k)} if key in ("generalized_force_scaled", "acceleration_scaled") else {"body_id": int(k+1)}
                maxima[key] = dict(error=value, limit=limits[key], state=int(start+i), **location)
                if key == "acceleration_scaled":
                    maxima[key].update(joint=model.joint(model.dof_jntid[k]).name,
                                       recorded=float(recorded[i,k]), predicted=float(predicted[i,k]),
                                       mass_condition_2=float(np.linalg.cond(mass[i])))
    return dict(states=len(states), maxima=maxima, failing_states=failing_states,
                passed=not any(failing_states.values()))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--robot", required=True)
    p.add_argument("--checkout", type=Path, required=True)
    p.add_argument("--models", type=Path, default=MODELS)
    for option in ("configs", "fk", "fd"):
        p.add_argument("--" + option, type=Path, required=True)
    args = p.parse_args()
    version, binary_digest = verify_engine(mujoco)
    model, row, model_digest = load_robot(args)
    states, config_digest = load_states(args.configs, model, row)
    def load(kind):
        return read_capture(getattr(args, kind), kind, model, row, model_digest, config_digest,
                            len(states), version, binary_digest)
    result = compare(model, states, load("fk"), load("fd"))
    result.update(robot=row["name"], model_commit=row["commit"], configs_sha256=config_digest,
                  native_sha256=binary_digest,
                  generalized_force_scaling="per DOF / max(1 N or N m, |applied|)",
                  acceleration_scaling="per DOF / max(1 m/s² or rad/s², |recorded|)")
    print(json.dumps(result, sort_keys=True, allow_nan=False))
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, KeyError, ValueError, subprocess.CalledProcessError, mujoco.FatalError) as exc:
        print(f"robot dynamics check: {exc}", file=sys.stderr)
        sys.exit(2)

#!/usr/bin/env python3
"""Capture unconstrained forward dynamics under applied generalized forces."""
from pathlib import Path

import mujoco

from common import capture, parser, run


def layout(model):
    bits = mujoco.mjtDisableBit
    model.opt.disableflags |= int(bits.mjDSBL_CONSTRAINT) | int(bits.mjDSBL_CONTACT) | int(bits.mjDSBL_ACTUATION)
    columns = []
    for i in range(model.nv):
        j = model.dof_jntid[i]
        kind = model.jnt_type[j]
        offset = i - model.jnt_dofadr[j]
        translation = kind == mujoco.mjtJoint.mjJNT_SLIDE or (kind == mujoco.mjtJoint.mjJNT_FREE and offset < 3)
        columns.append({"dof": i, "joint": model.joint(j).name, "offset": int(offset),
                        "unit": "m/s^2" if translation else "rad/s^2"})
    return columns, {"frame": "MuJoCo generalized velocity coordinates", "gravity_m_s2": model.opt.gravity.tolist(),
                     "constraints": False, "contact": False, "actuation": False, "applied_force": "qfrc_applied",
                     "quaternion_order": "wxyz", "passive_forces": "as configured by model"}


def accelerations(model, data, state):
    # Reset per sample, including actuator, applied Cartesian and solver warm-start state.
    mujoco.mj_resetData(model, data)
    data.qpos[:] = state[:model.nq]
    data.qvel[:] = state[model.nq:model.nq+model.nv]
    data.qfrc_applied[:] = state[model.nq+model.nv:]
    mujoco.mj_forward(model, data)
    return data.qacc


def main():
    p = parser(__doc__)
    p.add_argument("--configs", required=True, type=Path)
    capture(p.parse_args(), __file__, "fd", layout, accelerations)


if __name__ == "__main__":
    run(main)

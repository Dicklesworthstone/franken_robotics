#!/usr/bin/env python3
"""Capture world poses of all robot bodies in MuJoCo body-ID order."""
import mujoco
import numpy as np

from common import capture, parser, run


def layout(model):
    names = [model.body(i).name for i in range(1, model.nbody)]
    return ([{"body_id": i, "body": name, "columns": ["x_m", "y_m", "z_m", "qw", "qx", "qy", "qz"]}
             for i, name in enumerate(names, 1)],
            {"frame": "world", "orientation": "body-to-world", "quaternion_order": "wxyz",
             "joint_order": [model.joint(i).name for i in range(model.njnt)]})


def poses(model, data, state):
    data.qpos[:] = state[:model.nq]
    mujoco.mj_kinematics(model, data)
    result = np.column_stack((data.xpos[1:], data.xquat[1:]))
    if not np.all(np.abs(np.linalg.norm(result[:, 3:], axis=1) - 1) <= 1e-12):
        raise ValueError("oracle returned a non-unit body quaternion")
    return result


def main():
    from pathlib import Path
    p = parser(__doc__)
    p.add_argument("--configs", required=True, type=Path)
    capture(p.parse_args(), __file__, "fk", layout, poses)


if __name__ == "__main__":
    run(main)

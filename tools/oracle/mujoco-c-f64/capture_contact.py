#!/usr/bin/env python3
"""Record the sliding-box and resting-sphere contact references for N18a-20."""
# inputs: selected contact/*.xml scene and pinned MuJoCo native library
import argparse
from datetime import datetime, timezone
import io
import json
from pathlib import Path

import mujoco
import numpy as np

from common import FIXTURES, HERE, checked_version, digest, publication, run, write_capture


COLUMNS = ["time_s", "x_m", "y_m", "z_m", "vx_m_s", "vy_m_s", "vz_m_s",
           "contact_count", "penetration_m", "fx_N", "fy_N", "fz_N"]


def contact_row(model, data, ground, obj, wrench):
    force = np.zeros(3)
    depth, count = 0., 0
    for i in range(data.ncon):
        contact = data.contact[i]
        if contact.efc_address < 0 or {contact.geom1, contact.geom2} != {ground, obj}:
            continue
        mujoco.mj_contactForce(model, data, i, wrench)
        # Frame rows are world-space axes; the positive normal points from geom1 to geom2.
        sign = 1 if contact.geom2 == obj else -1
        force += sign * (contact.frame.reshape(3, 3).T @ wrench[:3])
        depth = max(depth, -contact.dist)
        count += 1
    return [data.time, *data.qpos[:3], *data.qvel[:3], count, depth, *force]


def simulate(model, case):
    data = mujoco.MjData(model)
    dt = model.opt.timestep
    if case == "box-slide":
        for _ in range(round(1 / dt)):
            mujoco.mj_step(model, data)
        data.time = 0
        data.qvel[:] = model.key("release").qvel
    # mj_step integrates positions after solving contact. Recompute the contact
    # at the recorded pose so forces, penetration, and velocity share one time.
    rows = np.empty((round(1 / dt) + 1, len(COLUMNS)), dtype="<f8")
    wrench = np.zeros(6)
    ground, obj = model.geom("ground").id, model.geom("object").id
    for i in range(len(rows)):
        mujoco.mj_forward(model, data)
        rows[i] = contact_row(model, data, ground, obj, wrench)
        if i + 1 < len(rows):
            mujoco.mj_step(model, data)
    if not np.isfinite(rows).all() or any(w.number for w in data.warning):
        raise ValueError("nonfinite trajectory or MuJoCo warning during contact capture")
    if case == "box-slide":
        # Retain a fixed early sliding window, including any detached samples.
        start, end = round(.04 / dt), round(.16 / dt)
        speed = np.linalg.norm(rows[[start, end], 4:6], axis=1)
        duration = rows[end, 0] - rows[start, 0]
        measured = (speed[0] - speed[1]) / duration
        expected = abs(model.opt.gravity[2]) * model.geom_friction[obj, 0]
        window = rows[start:end]
        mass = model.body_mass[model.body("object").id]
        impulse_rate = model.geom_friction[obj, 0] * dt * window[:, 11].sum() / (mass * duration)
        release_velocity = rows[0, 4:6]
        release_speed = np.linalg.norm(release_velocity)
        travel = np.dot(rows[-1, 1:3] - rows[0, 1:3], release_velocity / release_speed)
        final_speed = np.linalg.norm(rows[-1, 4:6])
        if travel <= 0 or final_speed > 1e-5:
            raise ValueError("the box did not complete its slide within the capture")
        summary = {"slide_window_s": [rows[start, 0], rows[end, 0]],
                   "deceleration_m_s2": measured, "coulomb_prediction_m_s2": expected,
                   "window_within_one_percent_of_mu_g": bool(abs(measured - expected) <= .01 * expected),
                   "contact_sample_fraction": float(np.mean(window[:, 7] > 0)),
                   "normal_impulse_prediction_m_s2": impulse_rate, "full_slide_distance_m": travel,
                   "full_slide_effective_deceleration_m_s2": release_speed**2 / (2 * travel),
                   "final_horizontal_speed_m_s": final_speed}
    else:
        # The window follows the impact and transient settling.
        settled = rows[round(.8 / dt):]
        summary = {"rest_window_s": [settled[0, 0], settled[-1, 0]],
                   "mean_penetration_m": float(settled[:, 8].mean()),
                   "mean_normal_force_N": float(settled[:, 11].mean()),
                   "weight_N": -model.body_mass[model.body("object").id] * model.opt.gravity[2],
                   "max_abs_vertical_speed_m_s": float(np.max(np.abs(settled[:, 6])))}
    return rows, summary


def source(path):
    return {"path": "tools/oracle/mujoco-c-f64/" + path.relative_to(HERE).as_posix(),
            "sha256": digest(path.read_bytes())}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--case", required=True, choices=("box-slide", "sphere-rest"))
    p.add_argument("--pin", required=True)
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    version, binary_hash = checked_version(args.pin)
    scene = HERE / "contact" / (args.case + ".xml")
    input_record = source(scene)
    expected = FIXTURES / "contact" / f"{args.case}.{version}.{input_record['sha256'][:12]}.fixture"
    status = publication(args.out, expected)
    model = mujoco.MjModel.from_xml_path(str(scene))
    rows, summary = simulate(model, args.case)
    payload = rows.tobytes()
    header = {"schema": "frob.oracle.contact/1", "kind": "oracle", "oracle": "mujoco-c-f64",
              "fixture_kind": args.case, "claim": "parity", "pin": version,
              "native_sha256": binary_hash, "admission_at_capture": status,
              "captured": datetime.now(timezone.utc).date().isoformat(), "script": source(Path(__file__).resolve()),
              "code_inputs": [source(HERE / name) for name in ("common.py", "engine_pin.py")],
              "inputs": [input_record], "count": len(rows), "layout": COLUMNS, "units": "SI",
              "conventions": {"frame": "world", "force": "total ground contact on object",
                              "penetration": "deepest active ground contact, positive into surface",
                              "timestep_s": model.opt.timestep, "settle_before_release_s": int(args.case == "box-slide")},
              "summary": summary, "data_sha256": digest(payload),
              "tolerance_note": "N18a-20 compares sliding deceleration to 1% and resting penetration to 5%."}
    write_capture(args.out, header, io.BytesIO(payload))
    print(json.dumps(summary, sort_keys=True, allow_nan=False))


if __name__ == "__main__":
    run(main)

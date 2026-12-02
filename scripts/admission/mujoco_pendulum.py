#!/usr/bin/env python3
"""Run BD-067's out-of-process MuJoCo dynamics admission test and gravity control.

Install the release named by mujoco-c-f64 in the oracle register into a separate
Python environment, then run this file with that interpreter. The JSON result
records the raw periods and the installed wheel's native library digest. This
probe does not update the registry or create fixtures.
"""

import argparse
import hashlib
import json
import math
from pathlib import Path
import sys
import tomllib


REGISTER = Path(__file__).resolve().parents[2] / "crates/frob-conformance/registry/oracles.toml"
THETA = 0.01
TOLERANCE = 1e-4


def period_prediction(gravity):
    return 2 * math.pi / math.sqrt(gravity) * (1 + THETA**2 / 16)


def measure(engine, gravity):
    model = engine.MjModel.from_xml_string(f"""
        <mujoco>
          <option timestep="0.001" integrator="RK4" gravity="0 0 {-gravity}"/>
          <worldbody>
            <body>
              <joint type="hinge" axis="0 1 0"/>
              <inertial pos="0 0 -1" mass="1" diaginertia="1e-10 1e-10 1e-10"/>
            </body>
          </worldbody>
        </mujoco>
    """)
    data = engine.MjData(model)
    data.qpos[0] = THETA
    crossings = []
    while data.time < 24 and len(crossings) < 11:
        t0, q0 = data.time, data.qpos[0]
        engine.mj_step(model, data)
        q1 = data.qpos[0]
        if not math.isfinite(q1):
            raise ValueError("nonfinite hinge trajectory")
        if q0 > 0 >= q1:
            crossings.append(t0 + (data.time - t0) * q0 / (q0 - q1))
    if len(crossings) != 11:
        raise ValueError("fewer than ten full swings in the observation interval")
    return [b - a for a, b in zip(crossings, crossings[1:])]


def observe(engine, pin):
    version = engine.mj_versionString()
    if version != pin["value"] or engine.__version__ != version:
        raise ValueError(f"expected MuJoCo {pin['value']}, got native {version}, bindings {engine.__version__}")
    root = Path(engine.__file__).parent
    # Official Linux, Windows and macOS wheel layouts.
    libraries = [root / f"libmujoco.so.{version}", root / "mujoco.dll",
                 root / f"libmujoco.{version}.dylib", root / "mujoco.framework/Versions/A/mujoco"]
    library = next((p for p in libraries if p.is_file()), None)
    if library is None:
        raise ValueError("could not locate native MuJoCo library in the installed wheel")
    digest = hashlib.sha256(library.read_bytes()).hexdigest()
    if pin["sha256"] and pin["sha256"] != digest:
        raise ValueError(f"MuJoCo binary mismatch: expected {pin['sha256']}, got {digest}")
    nominal, control = measure(engine, 9.81), measure(engine, 9.80)
    target = period_prediction(9.81)
    nominal_mean = math.fsum(nominal) / len(nominal)
    control_mean = math.fsum(control) / len(control)
    positive = abs(nominal_mean - target) <= TOLERANCE
    # Check that the control actually integrates the altered plant as well as
    # falling outside the nominal acceptance interval.
    control_caught = (abs(control_mean - target) > TOLERANCE
                      and abs(control_mean - period_prediction(9.80)) <= TOLERANCE)
    return dict(test="g2:mujoco-pendulum-period", version=version, native_sha256=digest,
                pin_has_digest=bool(pin["sha256"]), nominal_periods_s=nominal,
                nominal_mean_s=nominal_mean, predicted_s=target, tolerance_s=TOLERANCE,
                control_periods_s=control, control_mean_s=control_mean,
                control_caught=control_caught, passed=positive and control_caught)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.parse_args()
    try:
        import mujoco

        with REGISTER.open("rb") as registry:
            rows = tomllib.load(registry)["oracle"]
        pin = next(row["pin"] for row in rows if row["id"] == "mujoco-c-f64")
        result = observe(mujoco, pin)
    except (ImportError, OSError, ValueError) as exc:
        parser.exit(2, f"MuJoCo admission: {exc}\n")
    print(json.dumps(result, sort_keys=True, allow_nan=False))
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())

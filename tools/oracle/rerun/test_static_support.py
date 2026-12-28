"""Known forces, motor commands and counterexamples through the live pose exporter."""

import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import numpy as np

from export_mujoco_poses import export


def tray(width):
    sites = "".join(f'<site name="{name}" pos="{sx/3} {sy*width} 0"/>'
                    for name, sx, sy in [('FL', 1, 1), ('FR', 1, -1),
                                         ('RL', -1, 1), ('RR', -1, -1)])
    return f"""<mujoco><option gravity="0 0 -10"/><worldbody><body name="tray">
      <freejoint/><inertial pos=".15 .075 0" mass="40" diaginertia="1 1 1"/>
      {sites}<site name="counterbalance" pos="-.25 -.125 0"/></body></worldbody>
      <keyframe><key name="pose" qvel="6 -3 2 1 3 -2"/></keyframe></mujoco>"""


def arm(motor):
    return f"""<mujoco><option gravity="0 0 -10"/><worldbody><body name="arm">
      <joint name="shoulder" axis="0 1 0"/><site name="base"/><site name="load" pos="1 0 0"/>
      <inertial pos="1 0 0" mass="2" diaginertia="1 1 1"/></body></worldbody>
      <actuator>{motor}</actuator>
      <keyframe><key name="pose" qvel="8" ctrl="1"/></keyframe></mujoco>"""


@unittest.skipUnless(importlib.util.find_spec("mujoco") and importlib.util.find_spec("scipy"),
                     "requires the pinned external engine and SciPy")
class SupportTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def inputs(self, model, caps):
        xml = self.root / "model.xml"
        xml.write_text(model)
        recipe = {"robot": "test", "seed": 0, "impedance": "default", "vertical_force_caps_N": caps,
                  "stiffness_N_per_m": {name: [0, 0, 0] for name in caps},
                  "poses": [{"pose": 0, "keyframe": "pose", "stance": list(caps)}]}
        survey = self.root / "survey.json"
        survey.write_text(json.dumps(recipe))
        return xml, survey

    def solve(self, model, caps, name, payload_site=None):
        xml, survey = self.inputs(model, caps)
        out = self.root / name
        export(xml, survey, out, static_support=True, payload_site=payload_site)
        return json.loads((out / "pose-0.json").read_text())["static_support"]

    def test_exact_stance_boundary_and_support_polygon_counterexample(self):
        caps = dict.fromkeys(("FL", "FR", "RL", "RR"), 160)
        at_boundary = self.solve(tray(3/14), caps, "boundary")
        self.assertEqual(at_boundary["status"], "feasible")
        self.assertAlmostEqual(at_boundary["peak_utilization"], 1)
        for foot, expected in zip(caps, (160, 130, 110, 0)):
            self.assertAlmostEqual(at_boundary["normal_load_N"][foot], expected)
        np.testing.assert_allclose(at_boundary["generalized_balance_residual"], 0, atol=1e-11)
        # Same 640 N capacity for a 400 N weight, and COM still inside the footprint.
        # At b=1/5, the moment balances demand FL-RR=165 N but FL is capped at 160.
        excluded = self.solve(tray(1/5), caps, "narrow")
        self.assertEqual(excluded["status"], "infeasible")
        self.assertNotIn("normal_load_N", excluded)

    def test_asymmetric_geared_motor_ctrl_and_force_limit(self):
        motor = ('<general name="lift" joint="shoulder" gear="-2" gainprm="-4" '
                 'ctrlrange="-3 5" forcerange="-20 11"/>')
        xml, survey = self.inputs(arm(motor), {"base": 0})
        out = self.root / "good"
        subprocess.run([sys.executable, Path(__file__).with_name("export_mujoco_poses.py"),
                        xml, survey, out, "--static-support"], check=True)
        result = json.loads((out / "pose-0.json").read_text())["static_support"]
        actual, = result["motors"]
        self.assertEqual(actual["name"], "lift")
        self.assertEqual(actual["force_limits"], [-20, 11])
        self.assertAlmostEqual(actual["force"], 10)
        self.assertAlmostEqual(actual["ctrl"], -2.5)
        self.assertAlmostEqual(result["peak_utilization"], 10/11)
        for tag, disabled in (("force", motor.replace("-20 11", "-20 9")),
                              ("control", motor.replace("-3 5", "-2 5"))):
            self.assertEqual(self.solve(arm(disabled), {"base": 0}, tag)["status"], "infeasible")

    def test_unsupported_servo_and_bad_caps_refuse_without_partial_export(self):
        servo = '<position joint="shoulder" kp="20" ctrlrange="-1 1"/>'
        xml, survey = self.inputs(arm(servo), {"base": 80})
        out = self.root / "refused"
        with self.assertRaisesRegex(ValueError, "fixed-gain motors"):
            export(xml, survey, out, static_support=True)
        self.assertFalse(out.exists())
        xml, survey = self.inputs(tray(0.25), {"FL": -1})
        with self.assertRaisesRegex(ValueError, "nonnegative"):
            export(xml, survey, out, static_support=True)
        self.assertFalse(out.exists())

    def test_payload_weight_and_moment_with_independent_capacity_bound(self):
        caps = dict.fromkeys(("FL", "FR", "RL", "RR"), 160)
        result = self.solve(tray(.25), caps, "loaded", "counterbalance")
        loaded = result["payload_capacity"]
        self.assertEqual(loaded["status"], "bounded")
        # An extra 24 kg at (-.25,-.125) moves the system COM to (0,0).
        # Every foot then carries 160 N. Any larger load exceeds total capacity.
        self.assertAlmostEqual(loaded["max_additional_mass_kg"], 24)
        self.assertAlmostEqual(loaded["dual_upper_bound_kg"], 24)
        for load in loaded["normal_load_N"].values():
            self.assertAlmostEqual(load, 160)
        np.testing.assert_allclose(loaded["generalized_balance_residual"], 0, atol=2e-13)
        self.assertAlmostEqual(sum(result["normal_load_N"].values()), 400)
        # Moving the same load to the front left foot exhausts that foot sooner.
        shifted = self.solve(tray(.25), caps, "shifted", "FL")["payload_capacity"]
        # With COM fixed relative to the tray, FL-RR=150 N before loading.
        # Each new kilogram at FL adds 10 N to that difference.
        self.assertAlmostEqual(shifted["max_additional_mass_kg"], 1)
        self.assertAlmostEqual(shifted["dual_upper_bound_kg"], 1)
        self.assertAlmostEqual(shifted["normal_load_N"]["FL"], 160)
        self.assertAlmostEqual(shifted["normal_load_N"]["RR"], 0)

    def test_payload_motor_bottleneck_unbounded_pivot_and_unknown_site(self):
        motor = '<motor name="lift" joint="shoulder" gear="-2" ctrlrange="-11 11"/>'
        model = arm(motor)
        cap = self.solve(model, {"base": 0}, "tip", "load")["payload_capacity"]
        # 22 Nm shaft authority - 20 Nm arm weight, at g=10 and a 1 m lever.
        self.assertAlmostEqual(cap["max_additional_mass_kg"], .2)
        self.assertAlmostEqual(cap["dual_upper_bound_kg"], .2)
        self.assertAlmostEqual(cap["motors"][0]["ctrl"], 11)
        self.assertEqual(self.solve(model, {"base": 0}, "pivot", "base")["payload_capacity"]["status"],
                         "unbounded")
        with self.assertRaisesRegex(ValueError, "unknown payload site"):
            self.solve(model, {"base": 0}, "bad-site", "absent")
        self.assertFalse((self.root / "bad-site").exists())
        inadequate = arm(motor.replace("-11 11", "-9 9"))
        self.assertEqual(self.solve(inadequate, {"base": 0}, "no-start", "load")["payload_capacity"]["status"],
                         "baseline-infeasible")
        no_gravity = model.replace('gravity="0 0 -10"', 'gravity="0 0 0"')
        with self.assertRaisesRegex(ValueError, "enabled gravity"):
            self.solve(no_gravity, {"base": 0}, "no-gravity", "load")

    def test_declared_ground_plane_rejects_an_airborne_foot(self):
        caps = dict.fromkeys(("FL", "FR", "RL", "RR"), 160)
        xml, survey = self.inputs(tray(.25), caps)
        out = self.root / "on-ground"
        export(xml, survey, out, support_plane_z=0)
        result = json.loads((out / "pose-0.json").read_text())["static_support"]
        self.assertEqual(result["support_plane_z_m"], 0)
        airborne = tray(.25).replace(f'{1/3} 0.25 0"', f'{1/3} 0.25 0.01"', 1)
        xml, survey = self.inputs(airborne, caps)
        with self.assertRaisesRegex(ValueError, "FL.*support plane"):
            export(xml, survey, self.root / "partly-airborne", support_plane_z=0, payload_site="counterbalance")
        self.assertFalse((self.root / "partly-airborne").exists())

    def test_zero_headroom_boundary_clamps_solver_negative_zero(self):
        # Exact boundary pose (peak_utilization == 1.0) rotated in XY where HiGHS can
        # return mass ~ -8.5e-15 within primal tolerance; must not crash or emit negative mass.
        import math
        caps = dict.fromkeys(("FL", "FR", "RL", "RR"), 160)
        for theta in (0.3, 1.70):
            c, s = math.cos(theta / 2), math.sin(theta / 2)
            xml, survey = self.inputs(tray(3 / 14), caps)
            doc = json.loads(survey.read_text())
            doc["poses"][0]["qpos"] = [0, 0, 0, c, 0, 0, s]
            survey.write_text(json.dumps(doc))
            out = self.root / f"zero-headroom-{theta}"
            export(xml, survey, out, payload_site="FL")
            loaded = json.loads((out / "pose-0.json").read_text())["static_support"]["payload_capacity"]
            self.assertEqual(loaded["status"], "bounded")
            self.assertGreaterEqual(loaded["max_additional_mass_kg"], 0.0)
            self.assertGreaterEqual(loaded["dual_upper_bound_kg"], 0.0)
            self.assertLess(loaded["max_additional_mass_kg"], 1e-6)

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
      {sites}</body></worldbody>
      <keyframe><key name="pose" qvel="6 -3 2 1 3 -2"/></keyframe></mujoco>"""


def arm(motor):
    return f"""<mujoco><option gravity="0 0 -10"/><worldbody><body name="arm">
      <joint name="shoulder" axis="0 1 0"/><site name="base"/>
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

    def solve(self, model, caps, name):
        xml, survey = self.inputs(model, caps)
        out = self.root / name
        export(xml, survey, out, static_support=True)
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

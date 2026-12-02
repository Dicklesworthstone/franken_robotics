"""Live two-link dynamics, input integrity and conditioning checks for the external exporter."""

import importlib.util
import json
import math
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import numpy as np

from export_mujoco_poses import export
from contact_conditioning import read_groups, summarize


ARM = """<mujoco><worldbody><body name="upper">
  <joint name="shoulder" axis="0 0 1" type="hinge"/>
  <inertial pos=".5 0 0" mass="1" diaginertia=".05 .05 .05"/>
  <site name="elbow" pos="1 0 0"/>
  <body name="forearm" pos="1 0 0"><joint name="elbow_hinge" axis="0 0 1" type="hinge"/>
    <inertial pos=".5 0 0" mass="2" diaginertia=".1 .1 .1"/>
    <site name="tip" pos="1 0 0"/>
  </body></body></worldbody></mujoco>"""


@unittest.skipUnless(importlib.util.find_spec("mujoco"), "requires the pinned external MuJoCo wheel")
class PoseExportTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.model = self.root / "arm.xml"
        self.model.write_text(ARM)
        self.survey = self.root / "survey.json"
        self.recipe = {
            "robot": "two-link", "seed": 21, "impedance": "default",
            "stiffness_N_per_m": {"tip": [100, 200, 300], "elbow": [10, 20, 30]},
            "poses": [{"pose": i, "qpos": [0, angle], "stance": ["tip", "elbow"]}
                      for i, angle in enumerate((0, math.pi / 2))],
        }
        self.out = self.root / "matrices"

    def run_export(self, destination):
        self.survey.write_text(json.dumps(self.recipe))
        export(self.model, self.survey, destination)

    def test_actual_engine_matches_two_link_mass_and_stance_kinematics(self):
        self.run_export(self.out)
        files = sorted(self.out.glob("*.json"))
        self.assertEqual(len(files), 2)
        for i, path in enumerate(files):
            row = json.loads(path.read_text())
            # M from the translational and rotational kinetic energies of both links.
            c, s = (1, 0) if i == 0 else (0, 1)
            mass = [[2.9 + 2*c, .6 + c], [.6 + c, .6]]
            jacobian = [[-s, -s], [1+c, c], [0, 0], [0, 0], [1, 0], [0, 0]]
            np.testing.assert_allclose(row["M"], mass, atol=1e-13, rtol=0)
            np.testing.assert_allclose(row["J"], jacobian, atol=1e-13, rtol=0)
            self.assertEqual(row["D"], [100, 200, 300, 10, 20, 30])
            self.assertRegex(row["source"], r"^mujoco-c-f64@[0-9a-f]{64}$")
        # Drive the ordinary analyzer command on the exported JSON files.
        analysis = subprocess.run([sys.executable, Path(__file__).with_name("contact_conditioning.py"), *files],
                                  check=True, capture_output=True, text=True)
        survey, = json.loads(analysis.stdout)["surveys"]
        self.assertEqual([p["pose"] for p in survey["poses"]], [0, 1])
        self.assertGreater(survey["raw"]["range"][1], 1)
        self.recipe["stiffness_N_per_m"]["tip"][0] = 101
        other = self.root / "other"
        self.run_export(other)
        groups = read_groups(files + sorted(other.glob("*.json")))
        self.assertEqual(len(groups), 2)
        self.assertEqual(len({key[1] for key in groups}), 1)  # identical compiled model

    def test_late_invalid_pose_does_not_publish_partial_survey(self):
        for update in ({"pose": 0}, {"stance": ["tip", "tip"]}, {"stance": ["missing"]},
                       {"qpos": [0]}, {"qpos": [0, float("nan")]}):
            with self.subTest(update=update):
                self.recipe["poses"][1] = {"pose": 1, "qpos": [0, 0], "stance": ["tip"]} | update
                with self.assertRaises(ValueError):
                    self.run_export(self.out)
                self.assertFalse(self.out.exists())

    def test_refuses_to_overwrite_an_existing_survey(self):
        self.run_export(self.out)
        original = (self.out / "pose-0.json").read_bytes()
        with self.assertRaisesRegex(ValueError, "already exists"):
            self.run_export(self.out)
        self.assertEqual(original, (self.out / "pose-0.json").read_bytes())


if __name__ == "__main__":
    unittest.main()

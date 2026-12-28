"""Live two-link dynamics, input integrity and conditioning checks for the external exporter."""

import importlib.util
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import numpy as np

from export_mujoco_poses import export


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
        from contact_conditioning import read_groups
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

    def test_rotated_geom_and_body_offsets_agree_with_named_site(self):
        self.model.write_text(ARM.replace(
            '<site name="tip"', '<geom name="pad" type="sphere" size=".02" pos=".5 0 0" euler="0 0 90"/>'
            '<site name="tip"'))
        self.recipe["stiffness_N_per_m"] = {name: [1, 2, 3] for name in ("tip", "padpoint", "bodypoint")}
        for pose in self.recipe["poses"]:
            pose["stance"] = ["tip", "padpoint", "bodypoint"]
        self.recipe["stance_points"] = {
            "padpoint": {"geom": "pad", "xyz_local_m": [0, -.5, 0]},
            "bodypoint": {"body": "forearm", "xyz_local_m": [1, 0, 0]},
        }
        self.run_export(self.out)
        for path in self.out.glob("*.json"):
            row = json.loads(path.read_text())
            sites = np.asarray(row["stance_world_m"])
            blocks = np.asarray(row["J"]).reshape(3, 3, 2)
            for i in (1, 2):
                np.testing.assert_allclose(sites[i], sites[0], atol=1e-13)
                np.testing.assert_allclose(blocks[i], blocks[0], atol=1e-13)

    @unittest.skipUnless(os.environ.get("FROB_GO2_MJCF"), "set FROB_GO2_MJCF to the pinned Menagerie go2.xml")
    def test_go2_home_sole_jacobian_by_tangent_space_differences(self):
        import mujoco

        model_path = Path(os.environ["FROB_GO2_MJCF"])
        recipe = Path(__file__).with_name("examples") / "go2_home.json"
        export(model_path, recipe, self.out)
        row = json.loads((self.out / "pose-0.json").read_text())
        model = mujoco.MjModel.from_xml_path(str(model_path))
        data = mujoco.MjData(model)
        mujoco.mj_resetDataKeyframe(model, data, model.key("home").id)
        self.assertEqual(row["keyframe"], "home")
        np.testing.assert_array_equal(row["qpos"], data.qpos)
        mujoco.mj_kinematics(model, data)
        geoms = [model.geom(name).id for name in row["stance"]]
        self.assertEqual(len(geoms), 4)
        # Identify the material point independently as the bottom of each sphere
        # at home. Freeze that offset during perturbations of the configuration.
        offsets = []
        for i, geom in enumerate(geoms):
            self.assertEqual(model.geom_type[geom], mujoco.mjtGeom.mjGEOM_SPHERE)
            down = np.array([0., 0., -model.geom_size[geom, 0]])
            np.testing.assert_allclose(row["stance_world_m"][i], data.geom_xpos[geom] + down, atol=1e-12)
            offsets.append(data.geom_xmat[geom].reshape(3, 3).T @ down)
        jac = np.asarray(row["J"])
        self.assertEqual(jac.shape, (12, 18))
        eps = 1e-6
        for column, tangent in enumerate(np.eye(model.nv)):
            positions = []
            for direction in (-1., 1.):
                data.qpos[:] = row["qpos"]
                mujoco.mj_integratePos(model, data.qpos, tangent, direction * eps)
                mujoco.mj_kinematics(model, data)
                positions.append(np.concatenate([
                    data.geom_xpos[g] + data.geom_xmat[g].reshape(3, 3) @ offset
                    for g, offset in zip(geoms, offsets)
                ]))
            difference = (positions[1] - positions[0]) / (2 * eps)
            np.testing.assert_allclose(jac[:, column], difference, rtol=1e-7, atol=2e-9)

    def test_refuses_to_overwrite_an_existing_survey(self):
        self.run_export(self.out)
        original = (self.out / "pose-0.json").read_bytes()
        with self.assertRaisesRegex(ValueError, "already exists"):
            self.run_export(self.out)
        self.assertEqual(original, (self.out / "pose-0.json").read_bytes())


if __name__ == "__main__":
    unittest.main()

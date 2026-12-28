"""Live horizontal holding queries with closed-form sliding and tipping loads."""

import importlib.util
import json
import math
from pathlib import Path
import tempfile
import unittest

import numpy as np

from export_mujoco_poses import export


FEET = ("front-left", "front-right", "rear-left", "rear-right")
SITES = "".join(f'<site name="{name}" pos="{x} {y} -.5"/>'
                for name, (x, y) in zip(FEET, ((.3, .2), (.3, -.2), (-.3, .2), (-.3, -.2))))


def deck(gravity="0 0 -10"):
    return f"""<mujoco><option gravity="{gravity}"/><worldbody><body name="deck" pos="0 0 .5">
        <freejoint/><inertial pos="0 0 0" mass="10" diaginertia="1 1 1"/>
        {SITES}<site name="handle"/><site name="low" pos="0 0 -.5"/></body></worldbody>
        <keyframe><key name="rest"/></keyframe></mujoco>"""


@unittest.skipUnless(importlib.util.find_spec("mujoco") and importlib.util.find_spec("scipy"),
                     "requires the pinned external engine and SciPy")
class HoldingTests(unittest.TestCase):
    def solve(self, model, mu, direction=(1, 0), site="handle", cap=200):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            xml = root / "model.xml"
            xml.write_text(model)
            survey = root / "survey.json"
            survey.write_text(json.dumps({
                "robot": "known-answer", "seed": 1, "impedance": "default",
                "poses": [{"pose": 0, "keyframe": "rest", "stance": list(mu)}],
                "stiffness_N_per_m": {name: [0, 0, 0] for name in mu},
                "vertical_force_caps_N": dict.fromkeys(mu, cap), "friction_coefficients": mu,
            }))
            export(xml, survey, root / "out", hold_site=site, hold_direction=direction, static_support=True)
            return json.loads((root / "out/pose-0.json").read_text())

    def test_sliding_and_tipping_limits(self):
        for mu, expected in ((0, 0), (.25, 25), (.9, 60)):
            with self.subTest(mu=mu):
                result = self.solve(deck(), dict.fromkeys(FEET, mu))["horizontal_holding_capacity"]
                self.assertEqual(result["status"], "bracketed")
                # min(mu * 100 N, weight * half-length / handle height).
                self.assertAlmostEqual(result["attainable_load_N"], expected)
                self.assertAlmostEqual(result["upper_bound_N"], expected)
                reactions = result["loaded_witness"]["contact_forces_world_N"]
                actual = np.array([reactions[name] for name in FEET])
                np.testing.assert_allclose(actual.sum(axis=0), [-expected, 0, 100], atol=1e-10)
                self.assertTrue((np.linalg.norm(actual[:, :2], axis=1) <= mu*actual[:, 2] + 1e-10).all())
                if mu == .9:
                    np.testing.assert_allclose(actual[2:, 2], 0, atol=1e-10)

    def test_oblique_force_brackets_full_circle_and_separate_foot_grips(self):
        # Halfway between two inner polygon vertices, the true 25 N slip
        # limit lies beyond the attainable polygon endpoint but inside the bracket.
        angle = math.pi/32
        direction = (math.cos(angle)*3, math.sin(angle)*3)
        cap = self.solve(deck(), dict.fromkeys(FEET, .25), direction, "low")["horizontal_holding_capacity"]
        self.assertAlmostEqual(cap["attainable_load_N"], 25*math.cos(angle))
        self.assertAlmostEqual(cap["upper_bound_N"], 25)
        self.assertLess(cap["attainable_load_N"], cap["upper_bound_N"])
        # At floor height the front pair must carry 50 N (zero pitch moment).
        grips = dict(zip(FEET, (.5, .5, 0, 0)))
        mixed = self.solve(deck(), grips, site="low")["horizontal_holding_capacity"]
        self.assertAlmostEqual(mixed["attainable_load_N"], 25)
        self.assertAlmostEqual(mixed["upper_bound_N"], 25)
        for foot in FEET[2:]:
            self.assertAlmostEqual(mixed["loaded_witness"]["contact_forces_world_N"][foot][0], 0)

    def test_friction_needed_before_load_and_unresolved_inner_baseline(self):
        # Horizontal gravity already consumes 20 N. A normal-only starting
        # check would incorrectly rule out a further 5 N.
        mu = dict.fromkeys(FEET, .25)
        row = self.solve(deck("2 0 -10"), mu, site="low")
        self.assertEqual(row["static_support"]["status"], "infeasible")
        holding = row["horizontal_holding_capacity"]
        self.assertAlmostEqual(holding["attainable_load_N"], 5)
        self.assertAlmostEqual(holding["upper_bound_N"], 5)
        excluded = self.solve(deck("3 0 -10"), mu)["horizontal_holding_capacity"]
        self.assertEqual(excluded["status"], "baseline-infeasible")
        # An actual 24.95 N reaction fits the disk but falls between the
        # inscribed and circumscribed approximations in this direction.
        tilt = 2.495
        angle = math.pi/32
        gravity = f"{tilt*math.cos(angle)} {tilt*math.sin(angle)} -10"
        undecided = self.solve(deck(gravity), mu)["horizontal_holding_capacity"]
        self.assertEqual(undecided["status"], "baseline-unresolved")

    def test_motor_force_bottleneck_and_invalid_inputs(self):
        model = """<mujoco><worldbody><body name="slider"><joint name="x" type="slide" axis="1 0 0"/>
          <inertial pos="0 0 0" mass="1" diaginertia=".1 .1 .1"/><site name="pad"/><site name="handle"/>
          </body></worldbody><actuator><motor name="drive" joint="x" gear="2" ctrlrange="-6.5 8"/></actuator>
          <keyframe><key name="rest"/></keyframe></mujoco>"""
        holding = self.solve(model, {"pad": 0}, cap=0)["horizontal_holding_capacity"]
        self.assertAlmostEqual(holding["attainable_load_N"], 13)
        self.assertAlmostEqual(holding["upper_bound_N"], 13)
        self.assertAlmostEqual(holding["loaded_witness"]["motor_controls"][0], -6.5)
        with self.assertRaisesRegex(ValueError, "nonzero"):
            self.solve(model, {"pad": 1}, direction=(0, 0))
        with self.assertRaisesRegex(ValueError, "nonnegative"):
            self.solve(model, {"pad": -1})

    def test_zero_friction_boundary_emits_nonnegative_capacity(self):
        mu = dict.fromkeys(FEET, 0.0)
        holding = self.solve(deck("0 0 -10"), mu)["horizontal_holding_capacity"]
        self.assertEqual(holding["status"], "bracketed")
        self.assertGreaterEqual(holding["attainable_load_N"], 0.0)
        self.assertGreaterEqual(holding["upper_bound_N"], 0.0)
        self.assertLess(holding["upper_bound_N"], 1e-6)

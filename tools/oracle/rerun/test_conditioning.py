"""Analytic controls for the independent N38a-11 conditioning survey."""

import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import numpy as np

from contact_conditioning import (
    UNIT_ROUNDOFF, compare, condition, contact_hessian, read_groups, refinement,
)


class ConditioningTests(unittest.TestCase):
    def test_diagonal_scales_to_identity(self):
        raw, scaled = contact_hessian([[1, 0], [0, 1e6]], [[0, 0]], [0])
        self.assertEqual(condition(raw), 1e6)
        self.assertEqual(condition(scaled), 1)
        self.assertEqual(refinement(scaled, [1, -1]), (False, False))

    def test_correlated_two_coordinate_system(self):
        # Contact contributes both signs to J^T D J, including its off-diagonals.
        raw, scaled = contact_hessian([[0.1, 0], [0, 1e5]], [[1, -1000]], [0.9])
        np.testing.assert_allclose(raw, [[1, -900], [-900, 1e6]])
        self.assertAlmostEqual(condition(scaled), 19)
        self.assertGreater(condition(raw), 5.2e6)
        self.assertLess(condition(raw), 5.3e6)

    def test_roundoff_boundary_is_inclusive(self):
        self.assertEqual(UNIT_ROUNDOFF["half"] * 2048, 1)
        self.assertLess(UNIT_ROUNDOFF["half"] * 2047, 1)

    def test_bad_factor_and_slow_refinement_are_distinct(self):
        # First system is SPD in double but rounds to rank one in half.
        self.assertEqual(refinement(np.array([[1, 0.99999], [0.99999, 1]]), [1, -1]), (True, True))
        slow = np.array([[1, 0.999651], [0.999651, 1]])
        self.assertEqual(refinement(slow, [1.7997074, 1.1441659]), (False, True))

    def test_invalid_physical_inputs_refused(self):
        for mass, rows, diagonal in [
            ([[1, 2], [0, 1]], [[1, 0]], [1]),  # asymmetric
            ([[0]], [[1]], [1]),                 # singular mass masked by contact
            ([[1]], [[1]], [-1]),                # negative stiffness
            ([[1]], [[1, 1]], [1]),              # shape mismatch
            ([[1]], [[np.inf]], [1]),
        ]:
            with self.subTest(mass=mass, rows=rows, diagonal=diagonal):
                with self.assertRaises((ValueError, np.linalg.LinAlgError)):
                    contact_hessian(mass, rows, diagonal)

    def test_range_comparison(self):
        self.assertEqual(compare([30, 50], [30, 100])["status"], "reproduced")
        near = compare([29, 60], [30, 100])
        self.assertEqual(near["status"], "differs")
        self.assertTrue(near["within_factor_10"])
        self.assertFalse(compare([2, 100], [30, 100])["within_factor_10"])

    def test_cli_counts_and_provenance(self):
        base = dict(seed=22, pose=0, robot="hand-case", model_digest="hand-case-model",
                    source="development-oracle", impedance="default", J=[[0, 0]], D=[0])
        with tempfile.TemporaryDirectory() as directory:
            paths = [Path(directory) / f"pose{i}.json" for i in range(3)]
            # Different seeds must stay separate even with identical model and pose.
            for path, updates in zip(paths, [
                dict(M=[[2048, 0], [0, 1]]),
                dict(M=[[2047, 0], [0, 1]], pose=1),
                dict(M=[[2048, 0], [0, 1]], seed=23),
            ]):
                path.write_text(json.dumps(base | updates))
            with self.assertRaisesRegex(ValueError, "duplicate pose"):
                read_groups([paths[0], paths[0]])
            run = subprocess.run([sys.executable, Path(__file__).with_name("contact_conditioning.py"), *paths],
                                 check=True, capture_output=True, text=True)
            first, second = json.loads(run.stdout)["surveys"]
            self.assertEqual([p["pose"] for p in first["poses"]], [0, 1])
            self.assertEqual(len(second["poses"]), 1)
            self.assertEqual(first["raw"]["unit_roundoff_risk_share"]["half"], 0.5)
            self.assertEqual(first["scaled"]["unit_roundoff_risk_share"]["half"], 0)
            self.assertEqual(first["raw"]["extended_precision_extrema"], [2047, 2048])
            self.assertEqual(first["poses"][0]["sha256"], hashlib.sha256(paths[0].read_bytes()).hexdigest())
            self.assertNotIn("row20_comparison", first["raw"])


if __name__ == "__main__":
    unittest.main()

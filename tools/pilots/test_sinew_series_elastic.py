#!/usr/bin/env python3
"""Unit tests for tools/pilots/sinew_series_elastic.py (N15b-19, PILOT-SINEW-01)."""

from __future__ import annotations

import json
import math
import pathlib
import subprocess
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import sinew_series_elastic as sse


class SinewSeriesElasticPilotTests(unittest.TestCase):
    def test_hand_values_and_2ms_predicted_ratios(self) -> None:
        expected_omega = {
            "A": 131.7,
            "B": 263.4,
            "C": 589.0,
            "D": 294.5,
            "E": 506.9,
        }
        expected_ratio_2ms = {
            "A": 0.9943,
            "B": 0.9778,
            "C": 0.9037,
            "D": 0.9725,
            "E": 0.9255,
        }
        rep = sse.run_pilot()
        for row in rep["hand_cases"]:
            cid = row["case"]
            self.assertLess(
                abs(row["omega_rad_s"] - expected_omega[cid]) / expected_omega[cid],
                1e-3,
                msg=f"Case {cid} omega mismatch: {row['omega_rad_s']}",
            )
            self.assertLess(
                abs(row["pred_ratio_2ms"] - expected_ratio_2ms[cid]) / expected_ratio_2ms[cid],
                1e-3,
                msg=f"Case {cid} ratio mismatch: {row['pred_ratio_2ms']}",
            )

    def test_conservation_method_agreement_and_remedies(self) -> None:
        rep = sse.run_pilot()
        summary = rep["summary"]
        self.assertEqual(summary["midpoint_2ms_pass_cases"], ["A"])
        self.assertEqual(summary["midpoint_2ms_fail_cases"], ["B", "C", "D", "E"])
        self.assertLess(summary["max_energy_drift_rel"], 1e-12)
        self.assertLess(summary["max_momentum_drift_abs"], 1e-12)
        self.assertLess(summary["max_method_agree_rel"], 1e-4)
        self.assertTrue(summary["exact_exponential_all_pass"])
        self.assertTrue(summary["substep_x4_all_pass"])
        self.assertTrue(summary["both_negative_controls_caught"])
        self.assertEqual(summary["verdict"], "falsifier-rejected")

    def test_second_order_convergence_on_soft_and_mid_cases(self) -> None:
        rep = sse.run_pilot()
        for chk in rep["convergence_checks"]:
            if chk["case"] in {"A", "B", "D"}:
                self.assertAlmostEqual(chk["ratio_half_over_h"], 0.25, delta=0.025)

    def test_negative_controls_return_nonzero_and_match_numbers(self) -> None:
        script = pathlib.Path(__file__).resolve().parent / "sinew_series_elastic.py"
        p1 = subprocess.run(
            [sys.executable, "-I", "-B", str(script), "--plant", "explicit-euler"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertNotEqual(p1.returncode, 0)
        d1 = json.loads(p1.stdout)
        self.assertGreater(d1["energy_drift_rel"], 1e-12)

        p2 = subprocess.run(
            [sys.executable, "-I", "-B", str(script), "--plant", "unreflected-rotor"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertNotEqual(p2.returncode, 0)
        d2 = json.loads(p2.stdout)
        self.assertTrue(math.isclose(d2["omega_unreflected"], 2241.65, rel_tol=1e-3))

    def test_deterministic_d0_repeatability(self) -> None:
        r1 = json.dumps(sse.run_pilot(), sort_keys=True)
        r2 = json.dumps(sse.run_pilot(), sort_keys=True)
        self.assertEqual(r1, r2)


if __name__ == "__main__":
    unittest.main()

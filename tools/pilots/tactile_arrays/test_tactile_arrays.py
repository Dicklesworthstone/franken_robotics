"""Unit tests for the standalone double-precision tactile-arrays Hertz pilot (N20a-18)."""

import math
import unittest

from tactile_arrays import (
    KA_523_REL_TOL_F64,
    NOT_DUE_REASON,
    clipped_load_closed_form_n,
    decide_tactile_arrays,
    evaluate_grid,
    hertz_peak_pressure_pa,
    saturation_radius_m,
)


class TactileArraysHostTests(unittest.TestCase):
    def test_oracle_values(self) -> None:
        self.assertAlmostEqual(hertz_peak_pressure_pa(10.0, 0.004) / 1000.0, 298.415518, places=4)
        self.assertAlmostEqual(saturation_radius_m(200_000.0, 10.0, 0.004) * 1000.0, 2.968699, places=4)
        self.assertAlmostEqual(clipped_load_closed_form_n(200_000.0, 10.0, 0.004), 1.452109, places=5)

    def test_honest_resultant_cop_shear_and_saturation(self) -> None:
        delta_p = clipped_load_closed_form_n(200_000.0, 10.0, 0.004)
        for pitch in (0.001, 0.002):
            for placement in ("centre", "edge", "corner"):
                res = evaluate_grid(pitch, placement, 10.0, 0.004, None, 3.0, False)
                self.assertLess(res["rel_err_vs_p"], KA_523_REL_TOL_F64)
                self.assertLess(res["cop_err_m"], pitch / 10.0)
                self.assertLess(abs(res["shear_sum_n"] - 3.0) / 3.0, KA_523_REL_TOL_F64)

                sat = evaluate_grid(pitch, placement, 10.0, 0.004, 200_000.0, 0.0, False)
                self.assertLess(abs(sat["normal_sum_n"] - (10.0 - delta_p)) / 10.0, KA_523_REL_TOL_F64)

    def test_centre_sampling_mutant_ratios(self) -> None:
        expected_2mm = {"centre": 0.8705, "edge": 0.992, "corner": 1.031}
        expected_1mm = {"centre": 0.971, "edge": 0.984, "corner": 1.026}
        for pl, target in expected_2mm.items():
            res = evaluate_grid(0.002, pl, 10.0, 0.004, None, 0.0, True)
            self.assertAlmostEqual(res["normal_sum_n"] / 10.0, target, delta=0.002)
            self.assertGreater(res["rel_err_vs_p"], 1.0e-4)
        for pl, target in expected_1mm.items():
            res = evaluate_grid(0.001, pl, 10.0, 0.004, None, 0.0, True)
            self.assertAlmostEqual(res["normal_sum_n"] / 10.0, target, delta=0.002)
            self.assertGreater(res["rel_err_vs_p"], 1.0e-4)

    def test_not_due_and_falsifier_rules(self) -> None:
        self.assertEqual(decide_tactile_arrays(None, 0.99, 0.50, 0.05), ("withdrawn", NOT_DUE_REASON))
        self.assertEqual(decide_tactile_arrays("", 0.99, 0.50, 0.05), ("withdrawn", NOT_DUE_REASON))
        self.assertEqual(decide_tactile_arrays("   ", 0.99, 0.50, 0.05), ("withdrawn", NOT_DUE_REASON))
        self.assertEqual(decide_tactile_arrays("TASK-1", 0.70, 0.70, 0.10)[0], "fallback")
        self.assertEqual(decide_tactile_arrays("TASK-1", 0.95, 0.70, 0.30)[0], "fallback")
        self.assertEqual(decide_tactile_arrays("TASK-1", 0.95, 0.70, 0.20)[0], "fund")
        self.assertEqual(decide_tactile_arrays("TASK-1", 1.0, 0.0, 0.25)[0], "fund")

    def test_nonfinite_and_out_of_range_metrics_fail_closed(self) -> None:
        for taxel, resultant, cost in (
            (float("nan"), 0.90, 0.10),
            (0.95, float("nan"), 0.10),
            (0.95, 0.70, float("nan")),
            (float("inf"), 0.70, 0.10),
            (float("-inf"), 0.70, 0.10),
            (0.95, 0.70, -0.05),
            (-0.1, -0.2, 0.15),
            (0.7, -1.0, 0.15),
            (1.00001, 0.9, 0.15),
            (0.9, 1.00001, 0.15),
            (True, 0.5, 0.10),
        ):
            decision, _ = decide_tactile_arrays("TASK-1", taxel, resultant, cost)
            self.assertEqual(decision, "fallback", (taxel, resultant, cost))


if __name__ == "__main__":
    unittest.main()

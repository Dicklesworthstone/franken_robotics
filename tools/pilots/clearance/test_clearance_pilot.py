#!/usr/bin/env python3
"""Unit tests for PILOT-C-33 (N19b-25) clearance complexes prototype."""

from __future__ import annotations

import math
import random
import unittest

import numpy as np

from clearance_pilot import (
    cell_error_terms_m,
    classify_fixture,
    corner_obstacles,
    disc_screens_for_corner,
    doorway_obstacles,
    grid_clearance_against_rects,
    near_fit_exact_share,
    near_fit_monte_carlo,
    periodic_6_connected_reachable,
    rect_box_vertices,
    rectangle_vertices,
    run_pilot,
    signed_polygon_distance,
)


class ClearancePilotTests(unittest.TestCase):
    def test_error_term(self) -> None:
        t0, r0, e0 = cell_error_terms_m(0.05, 32, 0.40)
        self.assertAlmostEqual(t0, 0.035355339, places=5)
        self.assertAlmostEqual(r0, 0.039269908, places=5)
        self.assertAlmostEqual(e0, 0.074625247, places=5)

        _, _, e1 = cell_error_terms_m(0.0125, 128, 0.40)
        self.assertAlmostEqual(e1, 0.018656312, places=5)

        _, _, e2 = cell_error_terms_m(0.005, 512, 0.40)
        self.assertAlmostEqual(e2, 0.005989919, places=5)

    def test_corner_limit(self) -> None:
        limit = 2.0 * math.sqrt(2.0) * 0.90 - 2.0 * 0.60
        self.assertAlmostEqual(limit, 1.3455844, places=4)
        diag = math.hypot(0.60, 1.30)
        self.assertAlmostEqual(diag, 1.4317821, places=4)

    def test_near_fit_share(self) -> None:
        _, _, e_50 = cell_error_terms_m(0.05, 32, 0.40)
        band_2e = 2.0 * e_50
        self.assertAlmostEqual(band_2e, 0.149250, places=4)
        exact = near_fit_exact_share(0.149)
        self.assertAlmostEqual(exact, 0.5 * (0.149 ** 2) / 0.05, places=6)
        self.assertAlmostEqual(exact, 0.22201, places=4)
        mc = near_fit_monte_carlo(0.149, samples=200_000, seed=1925)
        self.assertLess(abs(mc - exact), 0.002)

    def test_disc_tests_wrong(self) -> None:
        s_pass = disc_screens_for_corner(1.30, 0.60, 0.90)
        s_fail = disc_screens_for_corner(1.40, 0.60, 0.90)
        # Circumscribed disc falsely refuses the 1.30 m passable body (1.432 > 0.90)
        self.assertFalse(s_pass["circumscribed_accepts"])
        # Inscribed disc falsely accepts the 1.40 m jamming body (0.60 <= 0.90)
        self.assertTrue(s_fail["inscribed_accepts"])

    def test_polygon_distance(self) -> None:
        unit_a = rect_box_vertices(0.0, 0.0, 1.0, 1.0)
        unit_sep = rect_box_vertices(1.006, 0.0, 2.006, 1.0)
        unit_ov = rect_box_vertices(0.998, 0.0, 1.998, 1.0)
        self.assertAlmostEqual(signed_polygon_distance(unit_a, unit_sep), 0.006, places=9)
        self.assertAlmostEqual(signed_polygon_distance(unit_a, unit_ov), -0.002, places=9)

    def test_periodic_heading(self) -> None:
        # 1x1 spatial cell with 32 headings where ONLY indices {31, 0, 1} (348.75..11.25 deg)
        # wrapping across psi = 0 are active; verify path exists between 350 deg and 10 deg.
        nh = 32
        mask = np.zeros((1, 1, nh), dtype=bool)
        mask[0, 0, 31] = True
        mask[0, 0, 0] = True
        mask[0, 0, 1] = True
        self.assertTrue(periodic_6_connected_reachable(mask, [(0, 0, 31)], [(0, 0, 1)]))
        # Contrast: without index 0 connecting 31 -> 1 across seam, must fail
        mask[0, 0, 0] = False
        self.assertFalse(periodic_6_connected_reachable(mask, [(0, 0, 31)], [(0, 0, 1)]))

    def test_vectorized_grid_matches_scalar_polygon_distance(self) -> None:
        rng = random.Random(42)
        obstacles = corner_obstacles(0.90)
        obs_polys = [rect_box_vertices(*o) for o in obstacles]
        xs = np.array([-0.5, 0.25, 0.72])
        ys = np.array([0.1, 0.45, 0.88])
        for _ in range(10):
            psi = rng.uniform(0.0, 2.0 * math.pi)
            g = grid_clearance_against_rects(xs, ys, psi, 1.15, 0.42, obstacles)
            for ix, xv in enumerate(xs.tolist()):
                for iy, yv in enumerate(ys.tolist()):
                    poly = rectangle_vertices(xv, yv, psi, 1.15, 0.42)
                    scalar = min(signed_polygon_distance(poly, ob) for ob in obs_polys)
                    self.assertAlmostEqual(float(g[ix, iy]), scalar, places=9)

    def test_negative_controls_caught(self) -> None:
        from clearance_pilot import evaluate_case, verify_witness_exact_collision_free

        # Control 1: omitting heading term rho*(delta/2) on near-limit rectangle corner produces
        # a witness cell containing colliding boundary poses (false witness).
        obs_corner = corner_obstacles(0.90)
        res_rect_omitted = classify_fixture(
            bounds=(-1.5, -0.05, 1.0, 1.9),
            delta_m=0.0125,
            headings=32,
            length_m=1.18,
            width_m=0.60,
            obstacles=obs_corner,
            start=(-1.1, 0.45, 0.0),
            goal=(0.45, 1.50, 0.5 * math.pi),
            variant="omit_heading_term",
        )
        res_rect_full = classify_fixture(
            bounds=(-1.5, -0.05, 1.0, 1.9),
            delta_m=0.0125,
            headings=32,
            length_m=1.18,
            width_m=0.60,
            obstacles=obs_corner,
            start=(-1.1, 0.45, 0.0),
            goal=(0.45, 1.50, 0.5 * math.pi),
            variant="none",
        )
        self.assertEqual(res_rect_omitted["verdict"], "witness")
        self.assertEqual(res_rect_full["verdict"], "unresolved")
        fw_rect, _ = verify_witness_exact_collision_free(res_rect_omitted, 1.18, 0.60, obs_corner)
        self.assertGreater(fw_rect, 0)

        # Control 2: omitting entire cell error e (raw c(q0) > 0) produces false route on doorway D=0.52 m.
        mut_door = evaluate_case(
            name="door_near_0.52m",
            fixture="doorway",
            bounds=(-0.75, -0.55, 0.75, 0.55),
            obstacles=doorway_obstacles(0.52),
            length_m=0.64,
            width_m=0.48,
            start=(-0.45, 0.0, 0.0),
            goal=(0.45, 0.0, 0.0),
            variant="omit_cell_error_e",
        )
        self.assertGreater(mut_door["false_witnesses"], 0)

        full = run_pilot(variant="none")
        self.assertEqual(full["verdict"], "falsifier-rejected")
        self.assertEqual(full["total_false_witnesses"], 0)
        self.assertEqual(full["total_false_cuts"], 0)
        self.assertTrue(full["planted_wall_flipped"])


if __name__ == "__main__":
    unittest.main()

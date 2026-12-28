#!/usr/bin/env python3
"""Unit tests for PILOT-C-33 (N19b-25) clearance complexes prototype."""

from __future__ import annotations

import math
import random
import unittest

import numpy as np

from clearance_pilot import (
    PLANTED_WALL_SPECS,
    cell_error_terms_m,
    classify_fixture,
    corner_obstacles,
    disc_screens_for_corner,
    doorway_obstacles,
    evaluate_planted_wall_single_cell,
    grid_clearance_against_rects,
    near_fit_exact_share,
    near_fit_monte_carlo,
    periodic_6_connected_reachable,
    planted_wall_corner_obstacles,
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
        self.assertEqual(full["total_unknown_oracles"], 0)
        self.assertEqual(full["total_unverified_cuts"], 0)
        self.assertTrue(full["planted_wall_flipped"])
        self.assertEqual(
            [row["lattice"] for row in full["planted_wall_per_resolution"]],
            ["default", "fine"],
        )
        for row in full["planted_wall_per_resolution"]:
            self.assertTrue(row["flipped"], row["lattice"])
            self.assertEqual(row["changed_se2_cells"], 2, row["lattice"])
            self.assertEqual(row["changed_physical_poses"], 1, row["lattice"])
            self.assertTrue(row["single_cell_outer_flipped"], row["lattice"])
            self.assertTrue(row["unreachable_twin_stays_connected"], row["lattice"])
        case_by_name = {c["name"]: c for c in full["cases"]}
        self.assertIn("rect_jam_1.40m", case_by_name)
        self.assertIn("rect_jam_1.36m", case_by_name)
        self.assertIn("rect_pass_1.30m", case_by_name)
        for case in full["cases"]:
            self.assertIn(case["oracle_status"], ("passable", "impassable"), case["name"])
            self.assertFalse(case["oracle_budget_exhausted"], case["name"])
            if case["brute_force_passable"] is False:
                self.assertTrue(case["oracle_exclusion_verified"], case["name"])
                self.assertIsNotNone(case["oracle_certificate"], case["name"])
            # AC2 closed-form limit monotonicity: no witness above limit, no cut below limit.
            if case["fixture"] == "ladder":
                limit_m = 2.0 * math.sqrt(2.0) * 0.90
                for pr in case["per_resolution"]:
                    if case["length_m"] < limit_m:
                        self.assertNotEqual(pr["verdict"], "cut", case["name"])
                    else:
                        self.assertNotEqual(pr["verdict"], "witness", case["name"])
            elif case["fixture"] == "rectangle":
                limit_m = 2.0 * math.sqrt(2.0) * 0.90 - 2.0 * 0.60
                for pr in case["per_resolution"]:
                    if case["length_m"] < limit_m:
                        self.assertNotEqual(pr["verdict"], "cut", case["name"])
                    else:
                        self.assertNotEqual(pr["verdict"], "witness", case["name"])

    def test_registered_rectangle_1_40m_fixture(self) -> None:
        from clearance_pilot import evaluate_case

        ev = evaluate_case(
            name="rect_jam_1.40m",
            fixture="rectangle",
            bounds=(-1.8, -0.1, 1.0, 2.3),
            obstacles=corner_obstacles(0.90),
            length_m=1.40,
            width_m=0.60,
            start=(-1.1, 0.45, 0.0),
            goal=(0.45, 1.75, 0.5 * math.pi),
            variant="none",
        )
        self.assertEqual(ev["length_m"], 1.40)
        self.assertEqual(ev["width_m"], 0.60)
        self.assertIs(ev["brute_force_passable"], False)
        self.assertEqual(ev["oracle_status"], "impassable")
        self.assertEqual(ev["oracle_method"], "exact_4x_heading_slice_cut")
        self.assertTrue(ev["oracle_exclusion_verified"])
        self.assertEqual(ev["false_witnesses"], 0)
        self.assertEqual(ev["false_cuts"], 0)
        self.assertEqual([pr["lattice"] for pr in ev["per_resolution"]], ["default", "fine"])
        for pr in ev["per_resolution"]:
            self.assertNotEqual(pr["verdict"], "witness")

    def test_planted_wall_single_cell_both_resolutions(self) -> None:
        rows = evaluate_planted_wall_single_cell(variant="none")
        self.assertEqual([r["lattice"] for r in rows], ["default", "fine"])
        for spec, row in zip(PLANTED_WALL_SPECS, rows):
            delta_m = float(spec["delta_m"])
            headings = int(spec["headings"])
            obs_open = planted_wall_corner_obstacles(
                float(spec["a_h_m"]), float(spec["a_v_m"]), float(spec["plant_open_m"])
            )
            obs_closed = planted_wall_corner_obstacles(
                float(spec["a_h_m"]), float(spec["a_v_m"]), float(spec["plant_closed_m"])
            )
            res_open = classify_fixture(
                bounds=spec["bounds"],
                delta_m=delta_m,
                headings=headings,
                length_m=float(spec["length_m"]),
                width_m=float(spec["width_m"]),
                obstacles=obs_open,
                start=spec["start"],
                goal=spec["goal"],
            )
            res_closed = classify_fixture(
                bounds=spec["bounds"],
                delta_m=delta_m,
                headings=headings,
                length_m=float(spec["length_m"]),
                width_m=float(spec["width_m"]),
                obstacles=obs_closed,
                start=spec["start"],
                goal=spec["goal"],
            )
            self.assertEqual(res_open["verdict"], "unresolved", spec["lattice"])
            self.assertEqual(res_closed["verdict"], "cut", spec["lattice"])
            diff = np.argwhere(res_open["outer"] ^ res_closed["outer"])
            self.assertEqual(len(diff), 2, spec["lattice"])
            self.assertTrue(row["flipped"], spec["lattice"])
            self.assertIsNotNone(row["bridge_cell"], spec["lattice"])
            self.assertIsNotNone(row["unreachable_twin_cell"], spec["lattice"])
            bx, by, bk = row["bridge_cell"]
            tx, ty, tk = row["unreachable_twin_cell"]
            self.assertEqual((bx, by), (tx, ty), spec["lattice"])
            self.assertEqual((bk - tk) % headings, headings // 2, spec["lattice"])
            self.assertTrue(bool(res_open["outer"][bx, by, bk]))
            self.assertFalse(bool(res_closed["outer"][bx, by, bk]))

            # Direct single-cell outer-complex modification (exact 1 cell changed) flips connectivity.
            outer_minus_bridge = res_open["outer"].copy()
            outer_minus_bridge[bx, by, bk] = False
            self.assertEqual(int(np.count_nonzero(res_open["outer"] ^ outer_minus_bridge)), 1)
            self.assertTrue(
                periodic_6_connected_reachable(res_open["outer"], res_open["starts"], res_open["goals"])
            )
            self.assertFalse(
                periodic_6_connected_reachable(outer_minus_bridge, res_open["starts"], res_open["goals"])
            )

            # Negative control: removing the unreachable pi-twin alone leaves outer connectivity True.
            outer_minus_twin = res_open["outer"].copy()
            outer_minus_twin[tx, ty, tk] = False
            self.assertEqual(int(np.count_nonzero(res_open["outer"] ^ outer_minus_twin)), 1)
            self.assertTrue(
                periodic_6_connected_reachable(outer_minus_twin, res_open["starts"], res_open["goals"])
            )

    def test_budget_exhaustion_preserves_unknown(self) -> None:
        from clearance_pilot import evaluate_case, home_plan_fixtures, lazy_brute_force_4x

        h_bounds, h_obs, h_queries = home_plan_fixtures()
        too_large = h_queries[2]
        # Disabling exact cuts with a tiny expansion budget forces live frontiers at exhaustion.
        exhausted = lazy_brute_force_4x(
            bounds=h_bounds,
            delta_m=0.0125,
            headings=128,
            length_m=too_large["length_m"],
            width_m=too_large["width_m"],
            obstacles=h_obs,
            start=too_large["start"],
            goal=too_large["goal"],
            factor=4,
            max_expansions=25,
            use_exact_cuts=False,
        )
        self.assertIsNone(exhausted["passable"])
        self.assertEqual(exhausted["status"], "unknown")
        self.assertTrue(exhausted["budget_exhausted"])
        self.assertFalse(exhausted["exclusion_verified"])

        # evaluate_case must preserve unknown and mark cuts as unverified (never silently verified).
        # At fine resolution (12.5 mm, 128 headings) this fixture classifies as "cut".
        ev = evaluate_case(
            name=too_large["name"],
            fixture="home_plan",
            bounds=h_bounds,
            obstacles=h_obs,
            length_m=too_large["length_m"],
            width_m=too_large["width_m"],
            start=too_large["start"],
            goal=too_large["goal"],
            resolutions=({"name": "fine", "delta_m": 0.0125, "headings": 128},),
            bf_oracle=exhausted,
        )
        self.assertEqual(ev["per_resolution"][0]["verdict"], "cut")
        self.assertIsNone(ev["brute_force_passable"])
        self.assertEqual(ev["oracle_status"], "unknown")
        self.assertTrue(ev["oracle_budget_exhausted"])
        self.assertEqual(ev["unverified_cuts"], 1)

        # Defense in depth: even a legacy dict {passable: False, budget_exhausted: True} stays unknown.
        ev_legacy = evaluate_case(
            name="door_cut_0.44m",
            fixture="doorway",
            bounds=(-0.75, -0.55, 0.75, 0.55),
            obstacles=doorway_obstacles(0.44),
            length_m=0.64,
            width_m=0.48,
            start=(-0.45, 0.0, 0.0),
            goal=(0.45, 0.0, 0.0),
            resolutions=({"name": "fine", "delta_m": 0.0125, "headings": 128},),
            bf_oracle={"passable": False, "budget_exhausted": True},
        )
        self.assertEqual(ev_legacy["per_resolution"][0]["verdict"], "cut")
        self.assertIsNone(ev_legacy["brute_force_passable"])
        self.assertEqual(ev_legacy["oracle_status"], "unknown")
        self.assertEqual(ev_legacy["unverified_cuts"], 1)

        # With default exact cuts enabled, the registered case is proved impassable without exhausting.
        proved = lazy_brute_force_4x(
            bounds=h_bounds,
            delta_m=0.0125,
            headings=128,
            length_m=too_large["length_m"],
            width_m=too_large["width_m"],
            obstacles=h_obs,
            start=too_large["start"],
            goal=too_large["goal"],
            factor=4,
        )
        self.assertIs(proved["passable"], False)
        self.assertEqual(proved["status"], "impassable")
        self.assertEqual(proved["method"], "exact_2d_inscribed_disc_cut")
        self.assertFalse(proved["budget_exhausted"])
        self.assertTrue(proved["exclusion_verified"])
        self.assertLessEqual(proved["exclusion_certificate"]["max_barrier_clearance_m"], -1e-12)
        self.assertGreater(proved["exclusion_certificate"]["barrier_cells"], 0)

    def test_exact_exclusion_negative_controls(self) -> None:
        from clearance_pilot import verify_2d_inscribed_disc_cut, verify_4x_heading_slice_cut

        # Tampered 2D barrier (marking a genuinely free doorway cell blocked) must be rejected.
        xs = np.array([-0.45, 0.0, 0.45], dtype=np.float64)
        ys = np.array([0.0], dtype=np.float64)
        obs = doorway_obstacles(0.66)
        fake_ok = np.array([[True], [False], [True]], dtype=bool)
        self.assertIsNone(
            verify_2d_inscribed_disc_cut(
                xs=xs,
                ys=ys,
                obstacles=obs,
                length_m=0.64,
                width_m=0.48,
                start_xy=[(0, 0)],
                goal_xy=[(2, 0)],
                ok_mask=fake_ok,
            )
        )

        # Tampered partial-endpoint mask: goal has 2 cells so start (1 unmasked cell at x=-0.45)
        # is picked as the smaller side; the second start cell at x=0.35 is genuinely free,
        # non-adjacent to x=-0.45 (separated by blocked doorway x=0.0), and falsely marked False.
        xs_p = np.array([-0.45, 0.0, 0.35, 0.45, 0.50], dtype=np.float64)
        obs_cut = doorway_obstacles(0.44)
        partial_ok = np.array([[True], [False], [False], [True], [True]], dtype=bool)
        self.assertIsNone(
            verify_2d_inscribed_disc_cut(
                xs=xs_p,
                ys=ys,
                obstacles=obs_cut,
                length_m=0.64,
                width_m=0.48,
                start_xy=[(0, 0), (2, 0)],
                goal_xy=[(3, 0), (4, 0)],
                ok_mask=partial_ok,
            )
        )

        # Empty start/goal point sets must cleanly return None (never OverflowError on -inf).
        self.assertIsNone(
            verify_2d_inscribed_disc_cut(
                xs=xs,
                ys=ys,
                obstacles=obs_cut,
                length_m=0.64,
                width_m=0.48,
                start_xy=[],
                goal_xy=[(2, 0)],
                ok_mask=fake_ok,
            )
        )

        # Passable corner rectangle L=1.30 m cannot be separated by heading slices 64 and 320.
        c_obs = corner_obstacles(0.90)
        xs_c = -1.8 + (np.arange(224, dtype=np.float64) + 0.5) * 0.0125
        ys_c = -0.1 + (np.arange(192, dtype=np.float64) + 0.5) * 0.0125
        self.assertIsNone(
            verify_4x_heading_slice_cut(
                xs=xs_c,
                ys=ys_c,
                bf_delta_m=0.0125,
                bf_headings=512,
                obstacles=c_obs,
                length_m=1.30,
                width_m=0.60,
                start_ks={0},
                goal_ks={128},
                k1=64,
                k2=320,
            )
        )

    def test_numpy_connectivity_and_dilation_fallbacks(self) -> None:
        from clearance_pilot import (
            _binary_dilation_4,
            _flood_fill_2d_4,
            _periodic_6_connected_reachable_numpy,
        )

        # 3D periodic wrap seam (31 -> 0 -> 1) reachable iff seam cell 0 is active.
        mask3 = np.zeros((3, 3, 32), dtype=bool)
        mask3[0, 1, 31] = True
        mask3[1, 1, 31] = True
        mask3[1, 1, 0] = True
        mask3[1, 1, 1] = True
        mask3[2, 1, 1] = True
        self.assertTrue(_periodic_6_connected_reachable_numpy(mask3, [(0, 1, 31)], [(2, 1, 1)]))
        mask3[1, 1, 0] = False
        self.assertFalse(_periodic_6_connected_reachable_numpy(mask3, [(0, 1, 31)], [(2, 1, 1)]))
        # Out-of-bounds and inactive endpoints cleanly return False.
        self.assertFalse(_periodic_6_connected_reachable_numpy(mask3, [(9, 9, 0)], [(2, 1, 1)]))

        # 2D 4-connected flood fill and 4-neighbor dilation (no diagonal leaks).
        ok2 = np.array(
            [
                [True, False, True],
                [False, True, True],
                [True, False, False],
            ],
            dtype=bool,
        )
        comp = _flood_fill_2d_4(ok2, [(0, 2)])
        expected_comp = np.array(
            [
                [False, False, True],
                [False, True, True],
                [False, False, False],
            ],
            dtype=bool,
        )
        np.testing.assert_array_equal(comp, expected_comp)
        dil = _binary_dilation_4(comp)
        expected_dil = np.array(
            [
                [False, True, True],
                [True, True, True],
                [False, True, True],
            ],
            dtype=bool,
        )
        np.testing.assert_array_equal(dil, expected_dil)

        # OOB or negative endpoint coordinates must cleanly return None (no negative-index wrap).
        from clearance_pilot import verify_2d_inscribed_disc_cut

        xs3 = np.array([-0.45, 0.0, 0.45], dtype=np.float64)
        ys3 = np.array([-0.1, 0.0, 0.1], dtype=np.float64)
        self.assertIsNone(
            verify_2d_inscribed_disc_cut(
                xs=xs3,
                ys=ys3,
                obstacles=doorway_obstacles(0.44),
                length_m=0.64,
                width_m=0.48,
                start_xy=[(-1, 0)],
                goal_xy=[(2, 0)],
                ok_mask=ok2,
            )
        )

    def test_near_fit_exact_share_general_bounds_and_wide_band(self) -> None:
        from clearance_pilot import near_fit_exact_share

        # Wide band beyond corner-triangle regime: exact integral over [0.70,0.90] x [0.45,0.70] for band=0.30 is 0.775.
        self.assertAlmostEqual(near_fit_exact_share(0.30), 0.775, places=12)
        # Sufficiently large band covers entire rectangle -> 1.0 (not 0.5).
        self.assertAlmostEqual(near_fit_exact_share(1.0), 1.0, places=12)
        # Non-touching bounds where D - b >= 0.10 everywhere -> exact share is 0.0 for band=0.05.
        self.assertAlmostEqual(near_fit_exact_share(0.05, (0.80, 1.00), (0.45, 0.70)), 0.0, places=12)
        # Zero band -> 0.0.
        self.assertEqual(near_fit_exact_share(0.0), 0.0)

    def test_non_integer_bounds_cover_domain_and_anisotropic_witness_checks_dy(self) -> None:
        from clearance_pilot import _pose_to_indices, build_clearance_grid, verify_witness_exact_collision_free

        # Non-integer span / delta_m = 1.0 / 0.30 = 3.333... must allocate 4 cells so 0.99 stays <= delta/2 from center
        bounds = (0.0, 0.0, 1.0, 1.0)
        xs, ys, _psis, _c = build_clearance_grid(bounds, 0.30, 4, 0.2, 0.2, [])
        self.assertEqual(len(xs), 4)
        self.assertEqual(len(ys), 4)
        [(ix, iy, _ik)] = _pose_to_indices(bounds, 0.30, 4, (0.99, 0.99, 0.0))
        self.assertLessEqual(abs(0.99 - float(xs[ix])), 0.15 + 1e-12)
        self.assertLessEqual(abs(0.99 - float(ys[iy])), 0.15 + 1e-12)

        # 1-column grid (nx=1, ny=3, delta_y=0.20) with obstacle intruding into cell (0, 2)'s y-extent must flag witness
        xs1 = np.array([0.0], dtype=np.float64)
        ys3 = np.array([0.1, 0.3, 0.5], dtype=np.float64)
        psis1 = np.array([0.0], dtype=np.float64)
        inner = np.ones((1, 3, 1), dtype=bool)
        false_w, bad_cfg = verify_witness_exact_collision_free(
            {
                "xs": xs1,
                "ys": ys3,
                "psis": psis1,
                "inner": inner,
                "starts": [(0, 0, 0)],
                "goals": [(0, 2, 0)],
            },
            length_m=0.04,
            width_m=0.04,
            obstacles=[(-0.5, 0.55, 0.5, 0.70)],
        )
        self.assertGreater(false_w, 0)
        self.assertIsNotNone(bad_cfg)


if __name__ == "__main__":
    unittest.main()

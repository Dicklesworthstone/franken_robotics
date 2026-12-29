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
    UNIT_ROUNDOFF, check_export, check_source, compare, condition, contact_hessian, pilot_observations, read_groups,
    refinement,
)


class ConditioningTests(unittest.TestCase):
    def test_diag_case_scales_to_one(self):
        # The skip-scaling control must leave the original spread visible.
        raw, scaled = contact_hessian([[1, 0], [0, 1e6]], [[0, 0]], [0])
        self.assertEqual(compare([condition(scaled)] * 2, [1, 1])["status"], "reproduced")
        self.assertEqual(compare([condition(raw)] * 2, [1, 1])["status"], "differs")

    def test_scaling_never_increases_kappa_on_spd_2x2(self):
        for ratio in (1., 10., 1000.):
            for rho in (-.99, -.5, 0., .5, .9):
                raw, scaled = contact_hessian([[1., ratio*rho], [ratio*rho, ratio**2]], [[0, 0]], [0])
                self.assertLessEqual(condition(scaled), condition(raw) * (1 + 1e-12))
                self.assertAlmostEqual(condition(scaled), (1+abs(rho))/(1-abs(rho)))

    def test_half_precision_unit_roundoff_is_2_pow_minus_11(self):
        self.assertEqual(UNIT_ROUNDOFF["half"], np.finfo(np.float16).eps / 2)
        self.assertEqual(UNIT_ROUNDOFF["half"], 2**-11)

    def test_fails_outright_is_not_not_converged(self):
        # Uniformly rescaling the right-hand side must not turn this case
        # into a factor breakdown or a failure to reduce the residual.
        slow = np.array([[1, .999651], [.999651, 1]])
        for factor in (2**-4, 2**4):
            rhs = factor * np.array([1.7997074, 1.1441659])
            self.assertEqual(refinement(slow, rhs), (False, True))

    def test_share_counts_sum_to_poses(self):
        # Analytic-only in-memory groups. Never emit them as survey files.
        def diagonal_group(robot, impedance):
            diagonal = [1000, 1000, 10000] if impedance == "default" else [100000, 100000, 1000000]
            poses = [dict(pose=i, state_sha256=f"{i:064x}", sha256=f"{i+201:064x}", raw=2048., scaled=1.,
                          fails_outright=False, not_converged_in_5=False) for i in range(201)]
            return dict(robot=robot, model_digest=hashlib.sha256(robot.encode()).hexdigest(),
                        source="development-oracle", seed=3, poses=poses,
                        fsim_pin="a"*40, fsim_revision="b"*40, fsim_dirty=False, stack_dev=True,
                        mass_kg=31.96314202, omitted_mass_kg=1.377, omitted_rigid_attachments=8,
                        stiffness=diagonal*(2 if robot == "g1-reduced-30" else 4), impedance=impedance,
                        stack_receipt="sr:"+"0"*64, fails_outright=0., not_converged_in_5=0.,
                        raw=dict(range=[2048., 2048.], extended_precision_extrema=[2048., 2048.],
                                 unit_roundoff_risk_share=dict(half=1., single=0., double=0.)),
                        scaled=dict(range=[1., 1.], extended_precision_extrema=[1., 1.],
                                    unit_roundoff_risk_share=dict(half=0., single=0., double=0.)))
        tables = [diagonal_group(n, "default") for n in ("g1-reduced-30", "quadruped-12", "threshold-cart-75")]
        tables.append(diagonal_group("g1-reduced-30", "near-rigid"))
        self.assertEqual(pilot_observations(tables, 3, 19)["values"]["kappa_u_ge_1_share_pct"], "0.0..0.0")
        self.assertFalse(pilot_observations(tables, 3, 20)["within_factor_10"])
        tables[0]["raw"]["unit_roundoff_risk_share"]["half"] = 200/201
        with self.assertRaisesRegex(ValueError, "risk count"):
            pilot_observations(tables, 3, 19)
        tables[0]["raw"]["unit_roundoff_risk_share"]["half"] = 1.
        tables[1]["fsim_revision"] = "c"*40
        with self.assertRaisesRegex(ValueError, "mixed stack"):
            pilot_observations(tables, 3, 19)
        tables[1]["fsim_revision"] = "b"*40
        tables[-1]["poses"][100]["state_sha256"] = "f"*64
        with self.assertRaisesRegex(ValueError, "paired pose"):
            pilot_observations(tables, 3, 20)

    def test_referee_requires_clean_pin_and_correct_dimensions(self):
        # Analytic dimensions and metadata only. No pilot receipt is generated.
        pose = dict(robot="threshold-cart-75", source="referee:fs_mbd@"+"a"*40,
                    stack_receipt="sr:"+"1"*64, fsim_pin="a"*40, fsim_revision="a"*40,
                    stack_dev=False, fsim_dirty=False, model_digest="0"*64,
                    joint_position=[0.]*4, stance_points_m=np.zeros((4, 3)),
                    M=np.eye(10), J=np.zeros((12, 10)))
        check_export(pose)
        for delta in (dict(fsim_dirty=True), dict(stack_dev=True), dict(fsim_revision="b"*40)):
            with self.assertRaisesRegex(ValueError, "clean pin"):
                check_export({**pose, **delta})
        check_export({**pose, "source": "development-oracle", "fsim_revision": "b"*40})
        for delta in (dict(M=np.eye(9)), dict(J=np.zeros((9, 10))), dict(joint_position=[0.]*3)):
            with self.assertRaisesRegex(ValueError, "dimensions"):
                check_export({**pose, **delta})

    def test_history_free_export_cannot_claim_the_referee(self):
        meta = dict(source="development-oracle", fsim_pin="a"*40, fsim_revision=None,
                    fsim_dirty=None, stack_dev=False, stack_receipt="sr:"+"1"*64)
        for revision in (None, meta["fsim_pin"], "b"*40):
            archive = dict(meta, fsim_revision=revision)
            check_source(archive)
            with self.assertRaisesRegex(ValueError, "clean pin"):
                check_source(dict(archive, source="referee:fs_mbd@" + meta["fsim_pin"]))
        for key in ("fsim_dirty", "fsim_revision", "fsim_pin"):
            with self.assertRaisesRegex(ValueError, "provenance"):
                check_source({k: v for k, v in meta.items() if k != key})
        for delta in (dict(fsim_revision="deadbeef"), dict(fsim_revision=1),
                      dict(fsim_dirty=False), dict(fsim_revision=meta["fsim_pin"], fsim_dirty=0)):
            with self.assertRaisesRegex(ValueError, "provenance"):
                check_source({**meta, **delta})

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
                                 check=True, capture_output=True, text=True, timeout=90)
            first, second = json.loads(run.stdout)["surveys"]
            self.assertEqual([p["pose"] for p in first["poses"]], [0, 1])
            self.assertEqual(len(second["poses"]), 1)
            self.assertEqual(first["raw"]["unit_roundoff_risk_share"]["half"], 0.5)
            self.assertEqual(first["scaled"]["unit_roundoff_risk_share"]["half"], 0)
            self.assertEqual(first["raw"]["extended_precision_extrema"], [2047, 2048])
            self.assertEqual(first["poses"][0]["sha256"], hashlib.sha256(paths[0].read_bytes()).hexdigest())
            self.assertNotIn("row20_comparison", first["raw"])
            with self.assertRaisesRegex(ValueError, "missing or duplicate"):
                pilot_observations([first, second], 22, 19)

    def test_step_zero_converged_well_conditioned_is_not_fails_outright(self):
        # Exact unit-diagonal SPD system where x_0 already hits single-precision working
        # accuracy on step 0 must never be classified as fails_outright=True.
        h = np.eye(6, dtype=np.float64)
        h[0, 1] = h[1, 0] = 0.00011045226130653266
        rhs = np.array([1.0, -1.0, 1.0, -1.0, 1.0, -1.0], dtype=np.float64)
        self.assertEqual(refinement(h, rhs), (False, False))

    def test_cli_referee_pose_without_stack_receipt_refused(self):
        # A pose claiming source="referee:fs_mbd@..." must never bypass check_export by omitting stack_receipt.
        pose = dict(
            seed=22,
            pose=0,
            robot="threshold-cart-75",
            model_digest="0" * 64,
            source="referee:fs_mbd@" + "a" * 40,
            impedance="default",
            M=np.eye(10).tolist(),
            J=np.zeros((12, 10)).tolist(),
            D=[0.0] * 12,
        )
        with tempfile.TemporaryDirectory() as directory:
            p = Path(directory) / "referee_no_receipt.json"
            p.write_text(json.dumps(pose))
            with self.assertRaisesRegex(ValueError, "invalid stack receipt"):
                read_groups([p])

    def test_diverging_after_step1_dip_and_nonfinite_overflow_report_fails_outright(self):
        # 5x5 block-diagonal SPD matrix combining a well-conditioned 2x2 block
        # (large initial residual that contracts on step 1) with an ill-conditioned
        # 3x3 block (half_cholesky spectral radius ~1.32) whose residual blows up by
        # step 10: min(residuals) < initial, yet final residual > initial, so
        # fails_outright must be True.
        h_div = np.zeros((5, 5), dtype=np.float64)
        h_div[:2, :2] = [[1.0, 0.3], [0.3, 1.0]]
        h_div[2:, 2:] = [
            [1.0, 0.7041, -0.0993],
            [0.7041, 1.0, -0.7757],
            [-0.0993, -0.7757, 1.0],
        ]
        rhs_div = np.array([10.0, -10.0, 1e-3, -1e-3, 1e-3], dtype=np.float64)
        self.assertEqual(refinement(h_div, rhs_div), (True, True))

        # Overflowing RHS causing non-finite residual in BLAS matmul must also report (True, True).
        h_big = np.array([[1.0, 0.999], [0.999, 1.0]], dtype=np.float64)
        rhs_big = np.array([1e38, -1e38], dtype=np.float64)
        self.assertEqual(refinement(h_big, rhs_big), (True, True))


if __name__ == "__main__":
    unittest.main()

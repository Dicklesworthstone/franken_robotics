"""Analytic and numerical invariants for training-only intervention fitting."""

import importlib.util
import itertools
import math
import sys
from pathlib import Path
import unittest


NUMPY_AVAILABLE = importlib.util.find_spec("numpy") is not None
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
if NUMPY_AVAILABLE:
    import numpy as np
    import nexar_wm_factors as factors


@unittest.skipUnless(NUMPY_AVAILABLE, "NumPy is unavailable")
class InterventionFactorTests(unittest.TestCase):
    def fit_moments(self, covariance, cross, **kwargs):
        return factors.factorize_covariances(covariance, cross, random_controls=0, **kwargs)

    def test_haufe_pattern_is_encoding_direction_not_ridge_filter(self):
        fitted = self.fit_moments([[2.0, 0.5], [0.5, 1.0]], [1.0, 0.0], method="interchange")
        np.testing.assert_allclose(fitted["filters"], [[4 / 7], [-2 / 7]], rtol=0, atol=1e-14)
        np.testing.assert_allclose(fitted["u"], [[7 / 4], [0]], rtol=0, atol=1e-14)
        np.testing.assert_allclose(fitted["v"].T @ fitted["u"], [[1]], rtol=0, atol=1e-14)
        self.assertGreater(abs(fitted["v"][1, 0]), 0.1)
        self.assertLess(abs(fitted["u"][1, 0]), 1e-14)

    def test_leace_diagonal_covariance_known_answer(self):
        fitted = self.fit_moments(np.diag([4.0, 1.0]), [2.0, 1.0])
        eraser = np.eye(2) - fitted["u"] @ fitted["v"].T
        np.testing.assert_allclose(eraser, [[0.5, -1], [-0.25, 0.5]], rtol=0, atol=1e-14)
        np.testing.assert_allclose(eraser @ [2.0, 1.0], [0, 0], rtol=0, atol=1e-14)
        np.testing.assert_allclose(eraser @ eraser, eraser, rtol=0, atol=1e-14)

    def test_interchange_known_answer_and_readout_assignment(self):
        fitted = self.fit_moments([[1.0, 0.5], [0.5, 1.0]], [1.0, 0.5], method="interchange")
        base, source = np.array([1.0, 0.0]), np.array([3.0, 2.0])
        edited = base - (base - source) @ fitted["v"] @ fitted["u"].T
        np.testing.assert_allclose(edited, [3.0, 1.0], rtol=0, atol=1e-14)
        np.testing.assert_allclose(edited @ fitted["filters"], source @ fitted["filters"], atol=1e-14)

    def test_joint_readouts_assigned_without_changing_kernel_component(self):
        rng = np.random.default_rng(8)
        transform = rng.normal(size=(7, 7))
        covariance = transform @ transform.T + np.eye(7)
        cross = rng.normal(size=(7, 3))
        fitted = self.fit_moments(covariance, cross, method="interchange", ridge_alpha=0.05)
        u, v, w = fitted["u"], fitted["v"], fitted["filters"]
        np.testing.assert_allclose(w.T @ u, np.eye(3), atol=1e-12)
        projector = u @ v.T
        for _ in range(20):
            base, source = rng.normal(size=(2, 7))
            edited = base - (base - source) @ v @ u.T
            np.testing.assert_allclose(edited @ w, source @ w, rtol=1e-12, atol=1e-12)
            np.testing.assert_allclose((np.eye(7) - projector) @ edited,
                                       (np.eye(7) - projector) @ base, atol=1e-12)

    def test_regularization_still_annihilates_empirical_cross_covariance(self):
        covariance = np.array([[4.0, 0.2, 0.0], [0.2, 1.0, 0.0], [0.0, 0.0, 0.0]])
        cross = np.array([[2.0], [1.0], [0.0]])
        for method in ("leace", "interchange"):
            fitted = self.fit_moments(covariance, cross, method=method, ridge_alpha=0.5)
            np.testing.assert_allclose(cross - fitted["u"] @ (fitted["v"].T @ cross), 0, atol=1e-13)
            np.testing.assert_allclose((covariance + 0.5 * np.eye(3)) @ fitted["filters"], cross, atol=1e-13)

    def test_haar_controls_have_same_rank_and_whitened_geometry(self):
        covariance = np.diag([4.0, 1.0, 9.0, 16.0])
        cross = np.array([[2, 0], [1, 0], [0, 3], [0, 4]], dtype=float)
        fitted = factors.factorize_covariances(covariance, cross, random_controls=4, seed=19)
        whitener = np.diag(1.0 / np.sqrt(np.diag(covariance)))
        root = np.diag(np.sqrt(np.diag(covariance)))
        for arm in fitted["random_controls"]:
            u, v = arm["u"], arm["v"]
            q = whitener @ u
            np.testing.assert_allclose(q, root @ v, atol=1e-13)
            np.testing.assert_allclose(q.T @ q, np.eye(2), atol=1e-13)
            self.assertEqual(np.linalg.matrix_rank(u @ v.T), fitted["rank"])
            self.assertEqual(arm["kind"], "random")
        self.assertFalse(np.allclose(fitted["random_controls"][0]["u"], fitted["u"]))

    def test_random_controls_repeat_per_seed_without_changing_global_rng(self):
        kwargs = {"covariance": np.diag([4.0, 1.0, 2.0]), "cross_covariance": [2, 1, 0],
                  "random_controls": 3}
        np.random.seed(999)
        before = np.random.get_state()
        first = factors.factorize_covariances(**kwargs, seed=33)
        after = np.random.get_state()
        self.assertEqual(before[0], after[0])
        np.testing.assert_array_equal(before[1], after[1])
        self.assertEqual(before[2:], after[2:])
        again = factors.factorize_covariances(**kwargs, seed=33)
        different = factors.factorize_covariances(**kwargs, seed=34)
        for left, right in zip(first["random_controls"], again["random_controls"]):
            np.testing.assert_array_equal(left["u"], right["u"])
            np.testing.assert_array_equal(left["v"], right["v"])
        self.assertFalse(np.allclose(first["random_controls"][0]["u"], different["random_controls"][0]["u"]))

    def test_raw_coordinate_conversion_matches_standardized_edits_for_every_arm(self):
        rng = np.random.default_rng(5)
        latents = rng.normal(size=(48, 4)) * [2, 0.5, 3, 0.125] + [1, 1, -4, 2]
        targets = np.column_stack((latents[:, 0] - latents[:, 2], latents[:, 1]))
        for method in ("leace", "interchange"):
            raw = factors.fit_intervention_factors(latents, targets, method=method, random_controls=3, seed=5)
            z = (latents - raw["mean"]) / raw["scale"]
            centered_targets = targets - raw["target_mean"]
            standardized = factors.factorize_covariances(
                z.T @ z / len(z), z.T @ centered_targets / len(z),
                method=method, ridge_alpha=1e-6, random_controls=3, seed=5,
            )
            np.testing.assert_allclose(raw["anchor"], latents.mean(axis=0), atol=1e-14)
            for raw_arm, std_arm in zip([raw, *raw["random_controls"]],
                                       [standardized, *standardized["random_controls"]]):
                for alpha in (0.0, 0.25, 1.0):
                    base, source = latents[:5], latents[5:10]
                    edit_raw = base - alpha * (base - source) @ raw_arm["v"] @ raw_arm["u"].T
                    edit_z = z[:5] - alpha * (z[:5] - z[5:10]) @ std_arm["v"] @ std_arm["u"].T
                    np.testing.assert_allclose(edit_raw, raw["mean"] + raw["scale"] * edit_z, atol=1e-12)

    def test_training_erasure_removes_joint_covariance_and_commutes_with_pooling(self):
        rng = np.random.default_rng(23)
        tokens = rng.normal(size=(40, 5, 6)) * np.arange(1, 7) + np.arange(6)
        pooled = tokens.mean(axis=1)
        targets = np.column_stack((pooled[:, 0] + pooled[:, 1], pooled[:, 3] - pooled[:, 5]))
        fitted = factors.fit_intervention_factors(pooled, targets, random_controls=0)
        erased_tokens = tokens - (tokens - fitted["anchor"]) @ fitted["v"] @ fitted["u"].T
        erased_pooled = pooled - (pooled - fitted["anchor"]) @ fitted["v"] @ fitted["u"].T
        np.testing.assert_allclose(erased_tokens.mean(axis=1), erased_pooled, atol=1e-13)
        cross = (erased_pooled - erased_pooled.mean(axis=0)).T @ (targets - targets.mean(axis=0)) / len(tokens)
        np.testing.assert_allclose(cross, 0.0, atol=1e-12)

    def test_constant_features_preserve_width_and_singular_support_controls(self):
        latents = np.array([[-2, -1, 7], [-2, 1, 7], [2, -1, 7], [2, 1, 7]], dtype=float)
        target = latents[:, 0] / 2 + latents[:, 1]
        fitted = factors.fit_intervention_factors(latents, target, ridge_alpha=0, random_controls=3)
        self.assertEqual(fitted["diagnostics"]["constant_feature_indices"], [2])
        self.assertEqual(fitted["diagnostics"]["covariance_support_rank"], 2)
        self.assertEqual(fitted["u"].shape, (3, 1))
        self.assertEqual(fitted["scale"][2], 1.0)
        for arm in [fitted, *fitted["random_controls"]]:
            np.testing.assert_array_equal(arm["u"][2], [0])
            np.testing.assert_array_equal(arm["v"][2], [0])

    def test_absent_and_dependent_targets_refuse_actual_rank(self):
        latents = np.array([[-1, -1], [-1, 1], [1, -1], [1, 1]], dtype=float)
        for method in ("leace", "interchange"):
            with self.assertRaisesRegex(factors.FactorError, "rank 0"):
                factors.fit_intervention_factors(latents, np.ones(4), method=method)
            with self.assertRaisesRegex(factors.FactorError, "rank 1; 2"):
                factors.fit_intervention_factors(latents, np.column_stack((latents[:, 0], 2 * latents[:, 0])), method=method)

    def test_rank_does_not_disappear_when_target_units_are_small(self):
        small = self.fit_moments(np.diag([4.0, 1.0]), np.array([2.0, 1.0]) * 1e-100)
        ordinary = self.fit_moments(np.diag([4.0, 1.0]), [2.0, 1.0])
        self.assertEqual(small["rank"], 1)
        np.testing.assert_allclose(small["u"] @ small["v"].T, ordinary["u"] @ ordinary["v"].T, atol=1e-14)

    def test_covariance_outside_supported_space_refuses(self):
        with self.assertRaisesRegex(factors.FactorError, "covariance support"):
            self.fit_moments(np.diag([1.0, 0.0]), [0.0, 1.0])
        with self.assertRaisesRegex(factors.FactorError, "input covariance support"):
            self.fit_moments(np.zeros((2, 2)), [1.0, 0.0], ridge_alpha=1.0)
        with self.assertRaisesRegex(factors.FactorError, "input covariance support"):
            self.fit_moments(np.diag([1.0, 0.0]), [0.0, 1.0], ridge_alpha=1.0)

    def test_ridge_preserves_weak_informative_directions(self):
        fitted = self.fit_moments(np.diag([1.0, 1e-12]), [0.0, 1e-6], ridge_alpha=1e-3)
        self.assertEqual(fitted["rank"], 1)
        self.assertEqual(fitted["diagnostics"]["covariance_support_rank"], 2)
        np.testing.assert_allclose(fitted["u"] @ fitted["v"].T, [[0, 0], [0, 1]], atol=1e-14)

    def test_invalid_numerics_dimensions_and_configuration_refuse(self):
        valid_x = [[-1.0, 0.0], [1.0, 0.0]]
        valid_y = [-1.0, 1.0]
        invalid_inputs = [
            ([], []), ([[1.0, 2.0]], [1.0]), ([[1.0, 2.0], [3.0]], [1, 2]),
            ([[float("nan"), 1], [2, 3]], valid_y), (valid_x, [float("inf"), 1]),
            ([[True, False], [False, True]], valid_y),
            ([[1 + 2j, 1], [2, 3]], valid_y), (valid_x, [1]),
            (np.zeros((2, factors.MAX_FEATURES + 1)), valid_y),
            (np.zeros((factors.MAX_SAMPLES + 1, 1)), np.zeros(factors.MAX_SAMPLES + 1)),
            (np.ones((2, 65)), np.ones((2, 65))),
        ]
        for x, y in invalid_inputs:
            with self.subTest(shape=np.shape(x) if isinstance(x, np.ndarray) else "list"):
                with self.assertRaises(factors.FactorError):
                    factors.fit_intervention_factors(x, y)
        for changes in ({"ridge_alpha": -1}, {"ridge_alpha": float("nan")},
                        {"ridge_alpha": True}, {"rank_rtol": 0}, {"rank_rtol": 1},
                        {"seed": -1}, {"seed": 2**64}, {"seed": True},
                        {"random_controls": 65}, {"random_controls": True}, {"method": "unknown"},
                        {"method": np.array(["leace", "interchange"])}):
            with self.subTest(changes=changes), self.assertRaises(factors.FactorError):
                factors.fit_intervention_factors(valid_x, valid_y, **changes)
        for covariance in ([[1.0, 0.5], [0.0, 1.0]], [[1.0, 2.0], [2.0, 1.0]]):
            with self.assertRaises(factors.FactorError):
                self.fit_moments(covariance, [1, 0])

    def test_finite_inputs_whose_arithmetic_overflows_refuse(self):
        with self.assertRaises(factors.FactorError):
            factors.fit_intervention_factors([[1e308, 0], [-1e308, 1]], [1, -1])
        with self.assertRaises(factors.FactorError):
            self.fit_moments(np.eye(2), [1e308, 1e308], method="interchange")

    def test_nonconstant_underflowing_feature_is_not_labelled_constant(self):
        with self.assertRaisesRegex(factors.FactorError, "variance underflowed"):
            factors.fit_intervention_factors(
                [[1.0, 1e-200], [-1.0, -1e-200]], [1.0, -1.0], random_controls=0,
            )

    def test_nonbinary_constant_features_and_targets_cannot_invent_a_concept(self):
        for value in (0.1, 0.3, 1.1):
            with self.subTest(value=value):
                latents = np.column_stack((np.arange(19, dtype=float), np.full(19, value)))
                fitted = factors.fit_intervention_factors(latents, latents[:, 0], random_controls=0)
                self.assertEqual(fitted["diagnostics"]["constant_feature_indices"], [1])
                self.assertEqual(fitted["scale"][1], 1.0)
                self.assertEqual(fitted["mean"][1], value)
                with self.assertRaisesRegex(factors.FactorError, "rank 0"):
                    factors.fit_intervention_factors(latents, np.full(19, value), random_controls=0)
                with self.assertRaises(factors.FactorError):
                    factors.fit_intervention_factors(np.full((19, 2), value), latents[:, 0], random_controls=0)

    def test_balanced_crossings_refuse_rank_zero_across_scales_and_row_orders(self):
        two_level_cases = (
            (0.0, 1.0),
            (0.1, 0.2),
            (1.0, math.nextafter(1.0, 2.0)),
            (float(2**53), float(2**53) + 2.0),
            (1e-100, math.nextafter(1e-100, 1.0)),
        )
        for a, b in two_level_cases:
            base_x = np.array([[a, 0.0], [a, 0.0], [b, 0.0], [b, 0.0]], dtype=float)
            base_y = np.array([a, b, a, b], dtype=float)
            for perm in itertools.permutations(range(4)):
                order = list(perm)
                for method in ("leace", "interchange"):
                    with self.subTest(a=a, b=b, perm=order, method=method):
                        with self.assertRaisesRegex(factors.FactorError, "rank 0; 1"):
                            factors.fit_intervention_factors(
                                base_x[order], base_y[order], method=method, random_controls=0,
                            )

        rng = np.random.default_rng(17)
        u_one = math.ulp(1.0)
        three_level_cases = (
            [0.0, 1.0, 3.0],
            [0.1, 0.2, 0.3],
            [1.0, 1.0 + u_one, 1.0 + 3.0 * u_one],
            [float(2**53), float(2**53) + 2.0, float(2**53) + 6.0],
        )
        for values in three_level_cases:
            base_x = np.array([[u, 0.0] for u in values for _ in values], dtype=float)
            base_y = np.array([v for _ in values for v in values], dtype=float)
            orders = (list(range(9)), list(reversed(range(9))), rng.permutation(9).tolist())
            for order in orders:
                for method in ("leace", "interchange"):
                    with self.subTest(values=values[0], order=order[:3], method=method):
                        with self.assertRaisesRegex(factors.FactorError, "rank 0; 1"):
                            factors.fit_intervention_factors(
                                base_x[order], base_y[order], method=method, random_controls=0,
                            )

        # Collinear features crossed with an independent target still report rank 0.
        grid = [(u, v, w) for u in (0.0, 1.0, 3.0) for v in (0.0, 1.0, 3.0) for w in (0.0, 1.0, 3.0)]
        collinear_x = np.array([[u, v, u + v] for u, v, _ in grid], dtype=float)
        indep_y = np.array([w for _, _, w in grid], dtype=float)
        for method in ("leace", "interchange"):
            with self.assertRaisesRegex(factors.FactorError, "rank 0; 1"):
                factors.fit_intervention_factors(
                    collinear_x, indep_y, method=method, ridge_alpha=0.0, random_controls=0,
                )

    def test_dependent_joint_concepts_refuse_at_actual_rank_in_adjacent_units(self):
        a = 1.0
        u = math.ulp(a)
        c = a + u
        x_two = np.array([[a, a], [a, c], [c, a], [c, c]], dtype=float)
        # Affine-shifted duplicate targets have true rank 1 despite opposite midpoint rounding.
        y_dup = np.array([[a, c], [a, c], [c, c + u], [c, c + u]], dtype=float)
        for method in ("leace", "interchange"):
            with self.assertRaisesRegex(factors.FactorError, "rank 1; 2"):
                factors.fit_intervention_factors(x_two, y_dup, method=method, random_controls=0)

        # Centered {-1, 1} target paired with raw adjacent X[:, 0] is also exact rank 1.
        for base, step in ((float(2**53), 2.0), (-float(2**54), 4.0)):
            hi = base + step
            x_big = np.array([[base, base], [base, hi], [hi, base], [hi, hi]], dtype=float)
            y_big = np.column_stack(([-1.0, -1.0, 1.0, 1.0], x_big[:, 0]))
            for method in ("leace", "interchange"):
                for ridge in (0.0, 1.0):
                    with self.assertRaisesRegex(factors.FactorError, "rank 1; 2"):
                        factors.fit_intervention_factors(
                            x_big, y_big, method=method, ridge_alpha=ridge, random_controls=0,
                        )

        # Three jointly requested targets where the third is y0 + y1 - a have actual rank 2.
        x_three = np.array(
            [[a, a, a], [a, c, c], [c, a, c], [c, c, a]], dtype=float,
        )
        y_rank2 = np.array(
            [[a, a, a], [a, c, c], [c, a, c], [c, c, a + 2.0 * u]], dtype=float,
        )
        for method in ("leace", "interchange"):
            with self.assertRaisesRegex(factors.FactorError, "rank 2; 3"):
                factors.fit_intervention_factors(x_three, y_rank2, method=method, random_controls=0)

        # One real target plus one scale-inflated independent 3x3 crossing has actual rank 1.
        vals = (0.0, 1.0, 3.0)
        grid = [(u_v, v_v, w_v) for u_v in vals for v_v in vals for w_v in vals]
        x_grid = np.array([[u_v, v_v] for u_v, v_v, _ in grid], dtype=float)
        y_mix = np.column_stack(([u_v for u_v, _, _ in grid], [1e12 * w_v for _, _, w_v in grid]))
        for method in ("leace", "interchange"):
            with self.assertRaisesRegex(factors.FactorError, "rank 1; 2"):
                factors.fit_intervention_factors(x_grid, y_mix, method=method, random_controls=0)
            with self.assertRaisesRegex(factors.FactorError, "rank 0; 2"):
                factors.fit_intervention_factors(
                    x_grid, np.column_stack((y_mix[:, 1], y_mix[:, 1] * 0.5)),
                    method=method, random_controls=0,
                )

    def test_correlated_adjacent_and_small_signal_fits_retain_exact_scale_and_controls(self):
        ridge = 1e-6
        for a, b in ((1.0, math.nextafter(1.0, 2.0)), (float(2**53), float(2**53) + 2.0)):
            half_step = (b - a) * 0.5
            x = np.array([[a, 0.0], [a, 0.0], [b, 0.0], [b, 0.0]], dtype=float)
            y = np.array([a, a, b, b], dtype=float)
            for method in ("leace", "interchange"):
                with self.subTest(a=a, method=method):
                    fitted = factors.fit_intervention_factors(
                        x, y, method=method, ridge_alpha=ridge, random_controls=3, seed=11,
                    )
                    self.assertEqual(fitted["rank"], 1)
                    self.assertEqual(fitted["diagnostics"]["constant_feature_indices"], [1])
                    np.testing.assert_allclose(fitted["scale"], [half_step, 1.0], rtol=1e-14, atol=0.0)
                    np.testing.assert_allclose(
                        fitted["filters"], [[half_step / (1.0 + ridge)], [0.0]], rtol=1e-14, atol=0.0,
                    )
                    np.testing.assert_allclose(
                        fitted["u"] @ fitted["v"].T, [[1.0, 0.0], [0.0, 0.0]], rtol=1e-13, atol=1e-13,
                    )
                    self.assertEqual(len(fitted["random_controls"]), 3)
                    np.testing.assert_array_equal(fitted["u"][1], [0.0])
                    np.testing.assert_array_equal(fitted["v"][1], [0.0])
                    for arm in fitted["random_controls"]:
                        np.testing.assert_allclose(arm["v"].T @ arm["u"], [[1.0]], rtol=1e-12, atol=1e-12)
                    unreg = factors.fit_intervention_factors(
                        x, y, method=method, ridge_alpha=0.0, random_controls=2, seed=11,
                    )
                    for arm in unreg["random_controls"]:
                        np.testing.assert_allclose(arm["v"].T @ arm["u"], [[1.0]], rtol=1e-12, atol=1e-12)
                        np.testing.assert_array_equal(arm["u"][1], [0.0])
                        np.testing.assert_array_equal(arm["v"][1], [0.0])

        # Small-signal correlation and tiny target units both remain resolvable with exact scale.
        x_sig = np.array([[0.0, 1.0], [0.0, -1.0], [1.0, 1.0], [1.0, -1.0]], dtype=float)
        for sig, expected_filter in ((1e-8, 0.5e-8 / (1.0 + ridge)),):
            y_sig = np.array([0.0, 1.0, sig, 1.0 + sig], dtype=float)
            for method in ("leace", "interchange"):
                fitted = factors.fit_intervention_factors(
                    x_sig, y_sig, method=method, ridge_alpha=ridge, random_controls=2, seed=13,
                )
                self.assertEqual(fitted["rank"], 1)
                np.testing.assert_allclose(fitted["scale"], [0.5, 1.0], rtol=1e-14, atol=0.0)
                np.testing.assert_allclose(
                    fitted["filters"], [[expected_filter], [-0.5 / (1.0 + ridge)]],
                    rtol=1e-7, atol=1e-14,
                )
                np.testing.assert_allclose(fitted["v"].T @ fitted["u"], [[1.0]], atol=1e-12)
                for arm in fitted["random_controls"]:
                    np.testing.assert_allclose(arm["v"].T @ arm["u"], [[1.0]], atol=1e-12)

        # Tiny-unit target retains rank 1 and exact scale.
        x_tiny = np.array([[0.0, 0.0], [0.0, 0.0], [2.0, 0.0], [2.0, 0.0]], dtype=float)
        y_tiny = np.array([-1e-200, -1e-200, 1e-200, 1e-200], dtype=float)
        for method in ("leace", "interchange"):
            fitted = factors.fit_intervention_factors(
                x_tiny, y_tiny, method=method, ridge_alpha=ridge, random_controls=2, seed=19,
            )
            self.assertEqual(fitted["rank"], 1)
            np.testing.assert_allclose(fitted["scale"], [1.0, 1.0], rtol=1e-14)
            np.testing.assert_allclose(
                fitted["filters"], [[1e-200 / (1.0 + ridge)], [0.0]], rtol=1e-13, atol=0.0,
            )
            np.testing.assert_allclose(fitted["u"] @ fitted["v"].T, [[1.0, 0.0], [0.0, 0.0]], atol=1e-13)

    def test_per_target_scaling_blocks_null_space_bypass_and_preserves_multi_unit_rank(self):
        # Planted negative: a large-scale target 0 must not hide an illegal null-space component on target 1.
        cov_singular = np.diag([1.0, 1.0, 0.0])
        cross_illegal = np.array([[1e8, 0.0], [0.0, 1.0], [0.0, 1.0]])
        for ridge in (0.0, 0.1):
            for method in ("leace", "interchange"):
                with self.subTest(ridge=ridge, method=method):
                    with self.assertRaisesRegex(factors.FactorError, "input covariance support"):
                        self.fit_moments(cov_singular, cross_illegal, method=method, ridge_alpha=ridge)

        # Positive observable: noiseless orthogonal multi-unit targets (1e11 scale ratio) keep full rank 2.
        x_orth = np.array([[-1.0, -1.0], [-1.0, 1.0], [1.0, -1.0], [1.0, 1.0]])
        y_multi = np.column_stack((x_orth[:, 0], 1e-11 * x_orth[:, 1]))
        for method in ("leace", "interchange"):
            with self.subTest(case="orthogonal_multi_unit", method=method):
                fitted = factors.fit_intervention_factors(x_orth, y_multi, method=method, ridge_alpha=0.0, random_controls=0)
                self.assertEqual(fitted["rank"], 2)
                np.testing.assert_allclose(fitted["filters"], [[1.0, 0.0], [0.0, 1e-11]], rtol=1e-12, atol=0.0)
                np.testing.assert_allclose(fitted["v"].T @ fitted["u"], np.eye(2), atol=1e-12)

        # Positive observable: correlated multi-unit targets at 1e8 scale ratio keep full projector & readout
        # precision in both modes (and at 1e11 ratio in LEACE without false rank collapse).
        cov_corr = np.array([[1.0, 0.3], [0.3, 1.0]])
        cross_corr_8 = np.array([[1.0, 0.0], [0.0, 1e-8]])
        for method in ("leace", "interchange"):
            fitted = self.fit_moments(cov_corr, cross_corr_8, method=method, ridge_alpha=0.0)
            self.assertEqual(fitted["rank"], 2)
            np.testing.assert_allclose(fitted["u"] @ fitted["v"].T, np.eye(2), atol=1e-14)
            np.testing.assert_allclose(fitted["v"].T @ fitted["u"], np.eye(2), atol=1e-7)
        fitted_leace_11 = self.fit_moments(cov_corr, np.array([[1.0, 0.0], [0.0, 1e-11]]), method="leace", ridge_alpha=0.0)
        self.assertEqual(fitted_leace_11["rank"], 2)
        np.testing.assert_allclose(fitted_leace_11["u"] @ fitted_leace_11["v"].T, np.eye(2), atol=1e-14)
        np.testing.assert_allclose(fitted_leace_11["v"].T @ fitted_leace_11["u"], np.eye(2), atol=1e-12)


if __name__ == "__main__":
    unittest.main()

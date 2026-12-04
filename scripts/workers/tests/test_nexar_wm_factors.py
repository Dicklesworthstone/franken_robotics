"""Analytic and numerical invariants for training-only intervention fitting."""

import importlib.util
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


if __name__ == "__main__":
    unittest.main()

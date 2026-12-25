"""Independent known answers for training-only off-manifold diagnostics."""

import json
import math
from pathlib import Path
import sys
import unittest
from unittest.mock import patch


WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))

try:
    import numpy as np
    import nexar_wm_manifold as manifold
except ImportError:
    np = manifold = None


@unittest.skipUnless(np is not None, "optional NumPy is required")
class ManifoldTests(unittest.TestCase):
    def setUp(self):
        self.training = np.array([[-2., -3.], [-2., -1.], [2., 1.], [2., 3.]])
        self.natural = np.array([[0., 0.], [1., 0.], [0., 1.], [2., 2.]])
        self.edited = np.array([[1., 1.], [5., -3.]])

    def assess(self, **changes):
        arguments = {
            "train_latents": self.training, "natural_heldout_latents": self.natural,
            "edited_heldout_latents": self.edited, "covariance_ridge": 1.,
        }
        arguments.update(changes)
        return manifold.assess_manifold(**arguments)

    def test_correlated_covariance_matches_independent_two_by_two_inverse(self):
        result = self.assess()
        # Population covariance [[4,4],[4,5]], plus I, has inverse
        # (1/14)*[[6,-4],[-4,5]]. This calculation does not use eigendecomposition.
        def distance(row):
            x, y = row
            return math.sqrt((6 * x*x - 8 * x*y + 5 * y*y) / 14)

        np.testing.assert_allclose(result["natural_distances"], [distance(row) for row in self.natural], rtol=1e-14, atol=1e-14)
        np.testing.assert_allclose(result["edited_distances"], [distance(row) for row in self.edited], rtol=1e-14, atol=1e-14)
        ordered = sorted(distance(row) for row in self.natural)
        expected_threshold = ordered[2] + .97 * (ordered[3] - ordered[2])
        self.assertAlmostEqual(result["threshold"], expected_threshold, places=14)
        self.assertEqual(result["edited_in_domain"], [True, False])
        self.assertEqual(result["edited_outliers"], [False, True])
        self.assertEqual(result["outlier_count"], 1)
        self.assertEqual(result["outlier_fraction"], .5)
        self.assertEqual(result["settings"]["coordinates"], "raw_features")
        self.assertEqual(result["settings"]["covariance_convention"], "population")
        self.assertNotIn("covariance", result["fit"])
        self.assertNotIn("causal_use_verdict", result)
        json.dumps(result, allow_nan=False)

    def test_one_dimensional_known_answer_and_exact_threshold_ties(self):
        result = manifold.assess_manifold(
            [[-2.], [2.]], [[0.], [1.], [2.], [3.]], [[3.], [4.]],
            covariance_ridge=1., quantile=1.,
        )
        self.assertEqual(result["fit"]["mean"], [0.])
        self.assertAlmostEqual(result["fit"]["covariance_eigenvalues"][0], 4., places=14)
        np.testing.assert_allclose(result["natural_distances"], np.arange(4) / math.sqrt(5), rtol=1e-14)
        self.assertAlmostEqual(result["threshold"], 3 / math.sqrt(5), places=14)
        self.assertEqual(result["edited_in_domain"], [True, False])
        self.assertFalse(any(result["natural_outliers"]))

    def test_equal_distance_edits_survive_rounded_training_midpoints(self):
        for a, b in [(0., 2.), (1e6, 1e6 + .1), (1., math.nextafter(1., 2.)), (2.**53, 2.**53 + 2.)]:
            radius = (b - a) / 2
            distance = radius / math.sqrt(1. + radius * radius)
            for x, y in [(a, b), (b, a)]:
                for train in [[[x], [y]], [[y], [x]]]:
                    with self.subTest(x=x, y=y, train=train):
                        result = manifold.assess_manifold(
                            train, [[x]], [[y], [math.nextafter(b, math.inf)]],
                            covariance_ridge=1.,
                        )
                        variance, = result["fit"]["covariance_eigenvalues"]
                        self.assertAlmostEqual(variance / (radius * radius), 1., places=14)
                        self.assertAlmostEqual(result["threshold"] / distance, 1., places=14)
                        self.assertEqual(result["natural_distances"][0], result["edited_distances"][0])
                        self.assertEqual(result["edited_in_domain"], [True, False])
                        self.assertEqual(result["outlier_fraction"], .5)

    def test_population_covariance_keeps_representable_subnormal_variance(self):
        radius = 2.**-537
        variance = math.ulp(0.)
        result = manifold.assess_manifold(
            [[-radius], [radius]], [[radius]], [[-radius], [2 * radius]], covariance_ridge=variance,
        )
        self.assertEqual(result["fit"]["covariance_eigenvalues"], [variance])
        self.assertEqual(result["fit"]["regularized_covariance_eigenvalues"], [2 * variance])
        self.assertAlmostEqual(result["threshold"], 1. / math.sqrt(2.), places=14)
        self.assertEqual(result["edited_in_domain"], [True, False])

    def test_ridge_whitening_can_bring_an_overflowing_difference_back_in_range(self):
        # The large row must not flush the tiny difference in another row of its block.
        tiny = math.ulp(0.)
        result = manifold.assess_manifold(
            [[1e308, 0.], [1e308, 0.]], [[1e308, 2 * tiny]],
            [[-1e308, 0.], [1e308, 2 * tiny], [1e308, 0.]], covariance_ridge=4.,
        )
        self.assertEqual(result["threshold"], tiny)
        self.assertEqual(result["edited_distances"], [1e308, tiny, 0.])
        self.assertEqual(result["edited_in_domain"], [False, True, True])
        json.dumps(result, allow_nan=False)
        with self.assertRaises(manifold.ManifoldError):
            manifold.assess_manifold([[1e308], [1e308]], [[1e308]], [[-1e308]], covariance_ridge=1.)

    def test_singular_training_covariance_penalizes_unseen_directions(self):
        result = manifold.assess_manifold(
            [[-1., -2.], [1., 2.]], [[0., 0.], [1., 2.]], [[2., -1.]],
            covariance_ridge=.5,
        )
        self.assertAlmostEqual(result["natural_distances"][1], math.sqrt(10 / 11), places=14)
        self.assertAlmostEqual(result["edited_distances"][0], math.sqrt(10), places=13)
        self.assertEqual(result["edited_outliers"], [True])
        self.assertEqual(result["outlier_fraction"], 1.)

    def test_constant_training_features_use_positive_ridge(self):
        result = manifold.assess_manifold(
            [[7., -2.], [7., -2.]], [[7., -2.], [8., -2.]], [[7., 0.]],
            covariance_ridge=.25,
        )
        self.assertEqual(result["fit"]["mean"], [7., -2.])
        self.assertEqual(result["fit"]["covariance_eigenvalues"], [0., 0.])
        self.assertEqual(result["natural_distances"], [0., 2.])
        self.assertEqual(result["edited_distances"], [4.])

    def test_only_training_rows_determine_center_and_metric(self):
        first = self.assess()
        shifted_heldout = self.assess(natural_heldout_latents=self.natural + 31, edited_heldout_latents=self.edited - 29)
        shifted_edits = self.assess(edited_heldout_latents=self.edited * 200)
        self.assertEqual(first["fit"], shifted_heldout["fit"])
        self.assertEqual(first["fit"], shifted_edits["fit"])
        self.assertNotEqual(first["threshold"], shifted_heldout["threshold"])
        self.assertEqual(first["threshold"], shifted_edits["threshold"])
        self.assertEqual(first["natural_distances"], shifted_edits["natural_distances"])

    def test_translation_orthogonal_and_uniform_scale_equivariance(self):
        reference = self.assess()
        rotation = np.array([[1., -1.], [1., 1.]]) / math.sqrt(2)
        shift = np.array([19., -3.])
        rotated = self.assess(
            train_latents=self.training @ rotation + shift,
            natural_heldout_latents=self.natural @ rotation + shift,
            edited_heldout_latents=self.edited @ rotation + shift,
        )
        scaled = self.assess(
            train_latents=self.training * 7, natural_heldout_latents=self.natural * 7,
            edited_heldout_latents=self.edited * 7, covariance_ridge=49.,
        )
        for transformed in (rotated, scaled):
            for key in ("natural_distances", "edited_distances"):
                np.testing.assert_allclose(transformed[key], reference[key], rtol=1e-13, atol=1e-13)
            self.assertAlmostEqual(transformed["threshold"], reference["threshold"], places=13)
            self.assertEqual(transformed["edited_in_domain"], reference["edited_in_domain"])

    def test_identical_state_keeps_exact_threshold_in_full_and_partial_blocks(self):
        # The natural state and the final edit are both single-row blocks.
        # A matrix product over the full block can use a different summation
        # order. Even one ULP changes a strict outlier comparison.
        rng = np.random.default_rng(2849)
        for width in (5, 8, 23, 32, 64):
            with self.subTest(width=width):
                training = rng.standard_normal((2 * width + 8, width))
                state = rng.standard_normal((1, width))
                copies = manifold.DISTANCE_BLOCK_ROWS + 1
                edits = np.repeat(state, copies, axis=0)
                result = manifold.assess_manifold(training, state, edits, covariance_ridge=.05)
                self.assertTrue(all(d == result["threshold"] for d in result["edited_distances"]))
                self.assertEqual(result["outlier_count"], 0)

    def test_distinct_edit_count_allows_stacked_arms_with_one_decomposition(self):
        stacked = np.vstack((self.edited, self.natural))
        real_eigh = np.linalg.eigh
        with patch.object(np.linalg, "eigh", wraps=real_eigh) as decomposition:
            result = self.assess(edited_heldout_latents=stacked)
        decomposition.assert_called_once()
        self.assertEqual(result["sample_counts"], {"natural_heldout": 4, "edited_heldout": 6})
        np.testing.assert_allclose(result["edited_distances"][2:], result["natural_distances"], rtol=1e-14, atol=1e-14)

    def test_empty_edits_preserve_natural_reference_without_a_false_zero_fraction(self):
        result = self.assess(edited_heldout_latents=np.empty((0, 2)))
        self.assertEqual(result["edited_distances"], [])
        self.assertEqual(result["edited_outliers"], [])
        self.assertEqual(result["edited_in_domain"], [])
        self.assertIsNone(result["outlier_fraction"])
        self.assertEqual(result["outlier_fraction_unavailable_reason"], "no_edited_states")
        self.assertEqual(result["outlier_count"], 0)
        self.assertEqual(result["threshold"], self.assess()["threshold"])

    def test_linear_quantile_and_single_reference_row_are_explicit(self):
        for quantile, expected in ((0., 0.), (.5, 1.), (.99, 1.98), (1., 2.)):
            with self.subTest(quantile=quantile):
                result = manifold.assess_manifold([[0.], [0.]], [[0.], [1.], [2.]], [[1.]], covariance_ridge=1., quantile=quantile)
                self.assertAlmostEqual(result["threshold"], expected, places=14)
                self.assertEqual(result["settings"]["quantile_method"], "linear")
        result = manifold.assess_manifold([[0.], [0.]], [[2.]], [[2.]], covariance_ridge=1.)
        self.assertEqual(result["threshold"], 2.)
        self.assertEqual(result["edited_in_domain"], [True])

    def test_raw_metric_does_not_silently_standardize_feature_units(self):
        first = manifold.assess_manifold([[0., 0.], [0., 0.]], [[1., 0.]], [[0., 1.]], covariance_ridge=1.)
        changed_units = manifold.assess_manifold([[0., 0.], [0., 0.]], [[1., 0.]], [[0., 100.]], covariance_ridge=1.)
        self.assertEqual(first["edited_distances"], [1.])
        self.assertEqual(changed_units["edited_distances"], [100.])

    def test_inputs_are_not_modified_and_noncontiguous_arrays_are_supported(self):
        training = np.asfortranarray(self.training)
        natural = self.natural[::-1]
        edited = self.edited[::-1]
        originals = [array.copy() for array in (training, natural, edited)]
        for array in (training, natural, edited):
            array.flags.writeable = False
        result = manifold.assess_manifold(training, natural, edited, covariance_ridge=1.)
        for array, original in zip((training, natural, edited), originals, strict=True):
            np.testing.assert_array_equal(array, original)
        np.testing.assert_allclose(result["natural_distances"], self.assess()["natural_distances"][::-1], rtol=1e-14, atol=1e-14)

    def test_invalid_shapes_dtypes_and_nonfinite_values_refuse_before_decomposition(self):
        invalid = [
            {"train_latents": [[1., 2.]]}, {"train_latents": [1., 2.]},
            {"natural_heldout_latents": np.empty((0, 2))},
            {"edited_heldout_latents": [[1., 2., 3.]]},
            {"edited_heldout_latents": np.empty((1, 0))},
            {"train_latents": [[True, False], [False, True]]},
            {"train_latents": [[1j, 2j], [2j, 1j]]},
            {"train_latents": [["one", "two"], ["three", "four"]]},
            {"train_latents": [[1., float("nan")], [2., 3.]]},
            {"natural_heldout_latents": [[float("inf"), 0.]]},
            {"edited_heldout_latents": [[float("-inf"), 0.]]},
        ]
        for changes in invalid:
            with self.subTest(changes=changes), patch.object(np.linalg, "eigh") as decomposition:
                with self.assertRaises(manifold.ManifoldError):
                    self.assess(**changes)
                decomposition.assert_not_called()

    def test_invalid_numeric_settings_and_callback_refuse(self):
        for value in (0, -1, True, None, "1", math.inf, math.nan, 10**1000):
            with self.subTest(ridge=value), self.assertRaises(manifold.ManifoldError):
                self.assess(covariance_ridge=value)
        for value in (-.1, 1.1, True, None, "0.99", math.inf, math.nan, 10**1000):
            with self.subTest(quantile=value), self.assertRaises(manifold.ManifoldError):
                self.assess(quantile=value)
        with self.assertRaisesRegex(manifold.ManifoldError, "checkpoint"):
            self.assess(checkpoint=12)

    def test_dimension_byte_and_work_limits_refuse_before_dense_allocation(self):
        for changes in (
            {"train_latents": np.broadcast_to([[0.]], (manifold.MAX_SAMPLES + 1, 1))},
            {"train_latents": np.broadcast_to([[0.]], (2, manifold.MAX_FEATURES + 1))},
        ):
            with patch.object(np.linalg, "eigh") as decomposition, self.assertRaises(manifold.ManifoldError):
                self.assess(**changes)
            decomposition.assert_not_called()
        for setting, limit, message in (("MAX_INPUT_BYTES", 1, "byte bound"), ("MAX_WORK_ELEMENTS", 1, "operation budget")):
            with patch.object(manifold, setting, limit), patch.object(manifold, "_finite_copy") as copying:
                with self.assertRaisesRegex(manifold.ManifoldError, message):
                    self.assess()
                copying.assert_not_called()

    def test_checkpoint_is_observed_between_distance_blocks_and_cancellation_propagates(self):
        calls = []
        with patch.object(manifold, "DISTANCE_BLOCK_ROWS", 1):
            self.assess(checkpoint=lambda: calls.append(len(calls)))
        self.assertGreaterEqual(len(calls), 2 * (len(self.natural) + len(self.edited)))

        class Cancelled(RuntimeError):
            pass

        def stop():
            raise Cancelled("deadline")

        with patch.object(np.linalg, "eigh") as decomposition, self.assertRaises(Cancelled):
            self.assess(checkpoint=stop)
        decomposition.assert_not_called()

    def test_finite_large_distances_do_not_overflow_when_squared(self):
        result = manifold.assess_manifold([[0., 0.], [0., 0.]], [[1., 1.]], [[1e200, 1e200]], covariance_ridge=1.)
        self.assertAlmostEqual(result["edited_distances"][0] / 1e200, math.sqrt(2), places=14)
        json.dumps(result, allow_nan=False)

    def test_large_constant_training_mean_does_not_overflow_its_sum(self):
        result = manifold.assess_manifold(
            np.full((4, 2), 1e308), np.full((1, 2), 1e308), np.full((1, 2), 1e308), covariance_ridge=1.,
        )
        self.assertEqual(result["fit"]["mean"], [1e308, 1e308])
        self.assertEqual(result["fit"]["covariance_eigenvalues"], [0., 0.])
        self.assertEqual(result["edited_distances"], [0.])

    def test_very_small_positive_ridge_retains_finite_large_nullspace_distance(self):
        result = manifold.assess_manifold([[0.], [0.]], [[0.]], [[1e100]], covariance_ridge=1e-300)
        self.assertAlmostEqual(result["edited_distances"][0] / 1e250, 1., places=14)

    def test_true_covariance_regularization_and_norm_overflows_refuse(self):
        invalid = (
            {"train_latents": [[-1e308, -1e308], [1e308, 1e308]]},
            {"train_latents": [[-1e154, 0.], [1e154, 0.]], "covariance_ridge": 1e308},
            {"train_latents": np.zeros((2, 4)), "natural_heldout_latents": np.zeros((1, 4)),
             "edited_heldout_latents": np.full((1, 4), 1e308)},
        )
        for changes in invalid:
            with self.subTest(changes=changes), self.assertRaises(manifold.ManifoldError):
                self.assess(**changes)

    def test_invalid_decomposition_cannot_silently_produce_a_report(self):
        with patch.object(np.linalg, "eigh", side_effect=np.linalg.LinAlgError("did not converge")):
            with self.assertRaises(manifold.ManifoldError):
                self.assess()
        with patch.object(np.linalg, "eigh", return_value=(np.array([-1., 2.]), np.eye(2))):
            with self.assertRaisesRegex(manifold.ManifoldError, "positive-semidefinite"):
                self.assess()
        with patch.object(np.linalg, "eigh", return_value=(np.array([math.nan, 2.]), np.eye(2))):
            with self.assertRaises(manifold.ManifoldError):
                self.assess()


if __name__ == "__main__":
    unittest.main()

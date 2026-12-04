"""Analytic invariants for grouped, train-normalized intervention effects."""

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
    import nexar_wm_effects as effects
except ImportError:
    np = effects = None

try:
    from scipy.stats import t as reference_student
except ImportError:
    reference_student = None


@unittest.skipUnless(np is not None, "optional NumPy is required")
class HeadEffectTests(unittest.TestCase):
    def test_population_trace_variance_and_normalized_change_known_answer(self):
        training = np.array([[-1., 0.], [1., 0.], [-1., 2.], [1., 2.]])
        fitted = effects.train_head_variance(training)
        np.testing.assert_array_equal(fitted["mean"], [0., 1.])
        self.assertEqual(fitted["variance"], 2.)
        self.assertEqual(fitted["train_rows"], 4)
        self.assertEqual(fitted["output_shape"], [2])
        self.assertEqual(fitted["convention"], "population_trace_covariance")
        observed = effects.normalized_head_effects([[0., 0.], [4., 6.]], [[2., 0.], [4., 6.]], variance=2.)
        np.testing.assert_allclose(observed, [2., 0.], atol=1e-15)
        scalar = effects.train_head_variance([-1., 1., -1., 1.])
        self.assertEqual(scalar["variance"], 1.)
        self.assertEqual(scalar["mean"].shape, ())

    def test_scale_translation_and_replicated_coordinate_invariance(self):
        training = np.array([[-1., 0.], [1., 0.], [-1., 2.], [1., 2.]])
        base, edited = training[:2], training[:2] + [2., -1.]
        denominator = effects.train_head_variance(training)["variance"]
        expected = effects.normalized_head_effects(base, edited, variance=denominator)
        for scale in (1e-150, 1e150, 7.):
            with self.subTest(scale=scale):
                actual = effects.normalized_head_effects(
                    base * scale, edited * scale,
                    variance=effects.train_head_variance(training * scale)["variance"],
                )
                np.testing.assert_allclose(actual, expected, rtol=1e-13)
        shifted = effects.train_head_variance(training + 1e8)
        self.assertEqual(shifted["variance"], denominator)
        duplicated = effects.train_head_variance(np.tile(training, (1, 3)))
        self.assertEqual(duplicated["variance"], 3 * denominator)
        np.testing.assert_allclose(
            effects.normalized_head_effects(np.tile(base, (1, 3)), np.tile(edited, (1, 3)), variance=duplicated["variance"]),
            expected, rtol=1e-13,
        )

    def test_constant_decimal_underflow_and_overflow_variances_refuse(self):
        for data in (np.full((17, 3), .1), [[0.], [1e-200]], [[-1e200], [1e200]], [[1.]]):
            with self.subTest(data=data):
                with self.assertRaises(effects.EffectError):
                    effects.train_head_variance(data)

    def test_shapes_nonfinite_values_and_byte_limits_refuse(self):
        for data in ([], [[]], [True, False], [1j, 2j], [0., float("nan")], [0., float("inf")]):
            with self.subTest(data=data):
                with self.assertRaises(effects.EffectError):
                    effects.train_head_variance(data)
        with self.assertRaises(effects.EffectError):
            effects.normalized_head_effects([[1.]], [1.], variance=1)
        for value in (0., -1., float("inf"), True):
            with self.subTest(variance=value):
                with self.assertRaises(effects.EffectError):
                    effects.normalized_head_effects([0.], [1.], variance=value)
        with patch.object(effects, "MAX_ARRAY_BYTES", 8):
            with self.assertRaises(effects.EffectError):
                effects.train_head_variance([0., 1.])
        with patch.object(effects, "MAX_SAMPLES", 2):
            with self.assertRaises(effects.EffectError):
                effects.train_head_variance([0., 1., 2.])


@unittest.skipUnless(np is not None, "optional NumPy is required")
class PairedBoundTests(unittest.TestCase):
    def test_constant_ratios_are_exact(self):
        for numerator, denominator in ((1., 1.), (3., 2.), (10., 1.)):
            with self.subTest(ratio=numerator / denominator):
                result = effects.paired_ratio_bounds([numerator] * 10, [denominator] * 10)
                self.assertEqual(result["lower_bound"], numerator / denominator)
                self.assertEqual(result["upper_bound"], numerator / denominator)
                self.assertEqual(result["geometric_mean"], numerator / denominator)
                self.assertEqual(result["sd_ln"], 0.)
                self.assertEqual(result["n"], 10)
                self.assertEqual(result["one_sided_level"], .95)
                self.assertEqual(result["central_coverage"], .90)

    def test_n38a08_known_log_ratio_fixture(self):
        logs = np.array([.1, .2] * 5)
        result = effects.paired_ratio_bounds(np.exp(logs), np.ones(10))
        expected_sd = math.sqrt(.025 / 9)
        expected_lower = math.exp(.15 - result["t"] * expected_sd / math.sqrt(10))
        expected_upper = math.exp(.15 + result["t"] * expected_sd / math.sqrt(10))
        self.assertAlmostEqual(result["mean_ln"], .15, places=14)
        self.assertAlmostEqual(result["sd_ln"], expected_sd, places=14)
        self.assertAlmostEqual(result["lower_bound"], expected_lower, places=14)
        self.assertAlmostEqual(result["upper_bound"], expected_upper, places=14)
        self.assertAlmostEqual(result["lower_bound"], 1.1269, places=4)

    def test_paired_log_estimator_is_not_a_ratio_of_means(self):
        a, b = np.array([2.] * 9 + [1000.]), np.array([1.] * 9 + [1000.])
        result = effects.paired_ratio_bounds(a, b)
        self.assertGreater(result["lower_bound"], 1.5)
        self.assertLess(float(a.mean() / b.mean()), 1.01)
        self.assertLess(result["lower_bound"], result["geometric_mean"])

    def test_permutation_scale_and_swapping_invariants(self):
        a, b = np.linspace(1., 3., 30), np.linspace(2., 4., 30)
        original = effects.paired_ratio_bounds(a, b)
        for scale in (1e-200, 1e200):
            common = effects.paired_ratio_bounds(a * scale, b * scale)
            alone = effects.paired_ratio_bounds(a * scale, b)
            for field in ("lower_bound", "upper_bound", "geometric_mean"):
                self.assertAlmostEqual(common[field] / original[field], 1., places=13)
                self.assertAlmostEqual(alone[field] / (scale * original[field]), 1., places=12)
        permutation = np.random.default_rng(2).permutation(len(a))
        permuted = effects.paired_ratio_bounds(a[permutation], b[permutation])
        swapped = effects.paired_ratio_bounds(b, a)
        self.assertAlmostEqual(permuted["lower_bound"], original["lower_bound"], places=14)
        self.assertAlmostEqual(swapped["lower_bound"], 1 / original["upper_bound"], places=14)
        self.assertAlmostEqual(swapped["upper_bound"], 1 / original["lower_bound"], places=14)
        self.assertNotAlmostEqual(swapped["lower_bound"], 1 / original["lower_bound"], places=6)

    def test_logs_handle_division_overflow_when_endpoints_are_representable(self):
        a = np.array([1e300, 1e-300] * 10)
        result = effects.paired_ratio_bounds(a, a[::-1])
        self.assertAlmostEqual(result["mean_ln"], 0., places=12)
        self.assertTrue(0 < result["lower_bound"] < 1 < result["upper_bound"] < math.inf)

    def test_nonpositive_small_n_and_unrepresentable_endpoints_refuse(self):
        for a, b in (
            ([1.] * 9, [1.] * 9),
            ([0.] * 10, [1.] * 10),
            ([1.] * 10, [-1.] * 10),
            ([float("nan")] * 10, [1.] * 10),
            ([1.] * 10, [1.] * 11),
            ([1e308] * 10, [1e-308] * 10),
        ):
            with self.subTest(a=a[0], b=b[0], n=len(a)):
                with self.assertRaises(effects.EffectError):
                    effects.paired_ratio_bounds(a, b)

    def test_student_table_exact_df_and_input_bounds(self):
        for df, expected in ((9, 1.833), (10, 1.812), (14, 1.761), (19, 1.729), (22, 1.717), (29, 1.699), (99, 1.660)):
            with self.subTest(df=df):
                self.assertLess(abs(effects.student_t95(df) - expected), .001)
        self.assertLess(effects.student_t95(22), 1.718)
        for df in (0, -1, True, 9., effects.MAX_DF + 1):
            with self.subTest(df=df):
                with self.assertRaises(effects.EffectError):
                    effects.student_t95(df)

    @unittest.skipUnless(reference_student is not None, "optional SciPy reference oracle is unavailable")
    def test_inverse_beta_quantile_is_upward_against_independent_oracle(self):
        degrees = [1, 2, 8, *range(9, 121), 1000, 10000, effects.MAX_DF]
        for df in degrees:
            with self.subTest(df=df):
                actual, exact = effects.student_t95(df), float(reference_student.ppf(.95, df))
                self.assertGreaterEqual(actual, exact)
                self.assertLess(actual - exact, 1e-7)
                self.assertLessEqual(float(reference_student.sf(actual, df)), .05)


@unittest.skipUnless(np is not None, "optional NumPy is required")
class EffectComparisonTests(unittest.TestCase):
    def compare(self, primary, random, **changes):
        options = {"effect_floor": .01, "group_ids": [f"group-{i:03d}" for i in range(len(primary))]}
        options.update(changes)
        return effects.compare_effects(primary, random, **options)

    def test_flooring_precedes_random_and_group_averaging(self):
        result = self.compare([.02], [[0., .4]], effect_floor=.1)
        self.assertEqual(result["floored_effects"]["primary"], [.1])
        self.assertEqual(result["floored_effects"]["random"], [[.1, .4]])
        self.assertEqual(result["floored_effects"]["random_mean"], [.25])
        self.assertEqual(result["pairs"], {"a": [.1], "b": [.25]})
        self.assertEqual(result["floor_counts"], {"primary": 1, "random_by_arm": [1, 0], "random_total": 1})
        self.assertEqual(result["bounds_unavailable_reason"], "fewer_than_ten_inference_units")

    def test_raw_midranks_preserve_ties_without_pvalue_claim(self):
        result = self.compare([0., 1., 2.], [[0., 0.], [0., 1.], [0., 1.]])
        self.assertEqual(result["ranks"]["midrank"], [2., 2.5, 3.])
        self.assertEqual(result["ranks"]["random_less"], [0, 1, 2])
        self.assertEqual(result["ranks"]["random_equal"], [2, 1, 0])
        self.assertEqual(result["ranks"]["basis"], "unfloored_normalized_effect")
        self.assertNotIn("p_value", result)

    def test_zero_effects_floor_to_exact_aa_identity(self):
        result = self.compare(np.zeros(10), np.zeros((10, 3)))
        self.assertEqual(result["bounds"]["lower_bound"], 1.)
        self.assertEqual(result["bounds"]["upper_bound"], 1.)
        self.assertEqual(result["floor_counts"]["primary"], 10)
        self.assertEqual(result["floor_counts"]["random_total"], 30)
        self.assertEqual(result["aa"]["bounds"]["lower_bound"], 1.)
        self.assertFalse(result["aa"]["clears_threshold"])
        self.assertNotIn("verdict", result)
        json.dumps(result, allow_nan=False)

    def test_equal_weight_group_means_do_not_gain_precision_by_duplication(self):
        primary = np.array([[i + 1., 3 * (i + 1.)] for i in range(10)]).reshape(-1)
        random = np.ones((20, 2))
        groups = [f"g{i}" for i in range(10) for _ in range(2)]
        original = self.compare(primary, random, group_ids=groups)
        indices = [0, 1] * 20 + list(range(2, 20))
        repeated = self.compare(primary[indices], random[indices], group_ids=[groups[i] for i in indices])
        np.testing.assert_allclose(original["pairs"]["a"], np.arange(1, 11) * 2.)
        self.assertEqual(original["bounds"]["n"], 10)
        self.assertEqual(repeated["bounds"]["n"], 10)
        for field in ("lower_bound", "upper_bound", "mean_ln", "sd_ln"):
            self.assertAlmostEqual(original["bounds"][field], repeated["bounds"][field], places=13)
        self.assertEqual(repeated["pairing"]["unit_sizes"][0], 40)
        self.assertEqual(original["pairing"]["estimand"], "geometric_mean_group_effect_ratio")

    def test_group_means_are_effect_means_not_mean_log_ratios(self):
        result = self.compare([1., 9.] * 10, np.ones((20, 1)), group_ids=[f"g{i}" for i in range(10) for _ in range(2)])
        self.assertEqual(result["bounds"]["geometric_mean"], 5.)
        self.assertNotEqual(result["bounds"]["geometric_mean"], 3.)
        self.assertIsNone(result["aa"])
        self.assertEqual(result["aa_unavailable_reason"], "fewer_than_two_random_arms")

    def test_clip_mode_requires_unique_declared_groups_for_bounds(self):
        primary, random = np.full(20, 2.), np.ones((20, 2))
        repeated = self.compare(primary, random, group_ids=["one-drive"] * 20, pairing_unit="clip")
        self.assertIsNone(repeated["bounds"])
        self.assertEqual(repeated["bounds_unavailable_reason"], "repeated_groups_in_clip_mode")
        self.assertIsNone(repeated["aa"]["bounds"])
        group = self.compare(primary, random, group_ids=["one-drive"] * 20)
        self.assertIsNone(group["bounds"])
        self.assertEqual(group["bounds_unavailable_reason"], "fewer_than_ten_inference_units")
        unique = self.compare(primary, random, pairing_unit="clip")
        self.assertEqual(unique["bounds"]["n"], 20)
        self.assertEqual(unique["bounds"]["lower_bound"], 2.)
        self.assertEqual(unique["pairing"]["estimand"], "geometric_mean_clip_effect_ratio")

    def test_selected_random_aa_arm_is_observed_not_a_causal_verdict(self):
        result = self.compare(np.full(10, 2.), np.tile([1., 1., 5.], (10, 1)), aa_arm=2)
        self.assertEqual(result["aa"]["arm_index"], 2)
        self.assertEqual(result["aa"]["bounds"]["lower_bound"], 5.)
        self.assertTrue(result["aa"]["clears_threshold"])
        self.assertEqual(result["estimator"]["implementation"], "python-worker")
        self.assertFalse(result["estimator"]["native_bitwise_parity_verified"])
        self.assertFalse(result["group_independence_attested"])

    def test_large_positive_means_do_not_overflow_before_division(self):
        result = self.compare(np.full(10, 5e307), np.full((10, 64), 1e308))
        self.assertEqual(result["bounds"]["lower_bound"], .5)
        self.assertEqual(result["aa"]["bounds"]["lower_bound"], 1.)
        self.assertEqual(result["bounds"]["n"], 10)

    def test_shapes_limits_floor_and_group_errors_refuse(self):
        cases = [
            ([1.], [[-1.]], {}),
            ([1.], [[float("inf")]], {}),
            ([1.], [1.], {}),
            ([1.], [[1.], [1.]], {}),
            ([1.], [[1.] * 65], {}),
            ([1.], [[1.]], {"effect_floor": 0}),
            ([1.], [[1.]], {"effect_floor": True}),
            ([1.], [[1.]], {"group_ids": []}),
            ([1.], [[1.]], {"group_ids": [""]}),
            ([1.], [[1.]], {"pairing_unit": "unknown"}),
            ([1.], [[1.]], {"aa_arm": 1}),
            ([1.], [[1.]], {"aa_arm": True}),
        ]
        for primary, random, options in cases:
            with self.subTest(options=options, random=random):
                with self.assertRaises(effects.EffectError):
                    self.compare(primary, random, **options)


if __name__ == "__main__":
    unittest.main()

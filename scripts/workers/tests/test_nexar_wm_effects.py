"""Analytic invariants for grouped, train-normalized intervention effects."""

import json
import math
import sys
import unittest
from fractions import Fraction
from pathlib import Path
from unittest.mock import patch

WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))

try:
    import nexar_wm_effects as effects
    import numpy as np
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

    def test_tiny_coordinate_changes_contribute_before_squaring_rounds_to_zero(self):
        edited = np.zeros((3, 64, 64))
        edited[0] = 2. ** -540
        edited[1, 0, 0] = 2. ** -534
        # 4096 * 2^-1080 = 2^-1068, the same energy as one 2^-534 change.
        actual = effects.normalized_head_effects(np.zeros_like(edited), edited, variance=1.)
        np.testing.assert_array_equal(actual, [2. ** -1068, 2. ** -1068, 0.])
        comparison = effects.compare_effects(
            actual, np.zeros((3, 1)), effect_floor=math.ulp(0.), group_ids=["x", "y", "z"],
        )
        self.assertEqual(comparison["ranks"]["midrank"], [2., 2., 1.5])
        self.assertEqual(comparison["floor_counts"]["primary"], 1)
        with self.assertRaises(effects.EffectError):
            effects.normalized_head_effects([[0., 0.]], [[1e154, 1e154]], variance=1.)

    def test_constant_decimal_underflow_and_overflow_variances_refuse(self):
        for data in (np.full((17, 3), .1), [[0.], [1e-200]], [[-1e200], [1e200]], [[1.]]):
            with self.subTest(data=data), self.assertRaises(effects.EffectError):
                effects.train_head_variance(data)

    def test_shapes_nonfinite_values_and_byte_limits_refuse(self):
        for data in ([], [[]], [True, False], [1j, 2j], [0., float("nan")], [0., float("inf")]):
            with self.subTest(data=data), self.assertRaises(effects.EffectError):
                effects.train_head_variance(data)
        with self.assertRaises(effects.EffectError):
            effects.normalized_head_effects([[1.]], [1.], variance=1)
        for value in (0., -1., float("inf"), True):
            with self.subTest(variance=value), self.assertRaises(effects.EffectError):
                effects.normalized_head_effects([0.], [1.], variance=value)
        with patch.object(effects, "MAX_ARRAY_BYTES", 8), self.assertRaises(effects.EffectError):
            effects.train_head_variance([0., 1.])
        with patch.object(effects, "MAX_SAMPLES", 2), self.assertRaises(effects.EffectError):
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

    def test_reciprocal_extremes_preserve_small_log_contributions_in_any_order(self):
        step = 2.**-46
        left = np.array([2.**900, 2.**-900] + [1. + step] * 8)
        right = np.array([2.**-900, 2.**900] + [1.] * 8)
        expected = 8 * math.log1p(step) / 10
        original = effects.paired_ratio_bounds(left, right)
        for shift in range(len(left)):
            with self.subTest(shift=shift):
                bounds = effects.paired_ratio_bounds(np.roll(left, shift), np.roll(right, shift))
                self.assertAlmostEqual(bounds["mean_ln"], expected, delta=2 * math.ulp(expected))
                self.assertEqual(bounds["geometric_mean"], math.exp(expected))
                self.assertEqual(bounds, original)

    def test_nearby_large_logs_keep_their_spread_around_a_rounded_mean(self):
        # The exact mean lies halfway between adjacent floating-point values.
        logs = [600., math.nextafter(600., math.inf)] * 5
        bounds = effects.paired_ratio_bounds(np.exp(logs), np.ones(10))
        expected = math.ulp(600.) / 2 * math.sqrt(10 / 9)
        self.assertAlmostEqual(bounds["sd_ln"], expected, delta=2 * math.ulp(expected))

    def test_constant_subnormal_log_does_not_depend_on_first_scale(self):
        tiny = math.ulp(0.)
        left, right = np.array([tiny, 3 * tiny] * 5), np.array([1., 3.] * 5)
        bounds = effects.paired_ratio_bounds(left, right)
        self.assertEqual(bounds, effects.paired_ratio_bounds(left[::-1], right[::-1]))
        self.assertEqual(bounds["lower_bound"], tiny)
        self.assertEqual(bounds["sd_ln"], 0.)
        self.assertAlmostEqual(bounds["mean_ln"], math.log(tiny), delta=math.ulp(math.log(tiny)))

    def test_logs_handle_division_overflow_when_endpoints_are_representable(self):
        a = np.array([1e300, 1e-300] * 10)
        result = effects.paired_ratio_bounds(a, a[::-1])
        self.assertAlmostEqual(result["mean_ln"], 0., places=12)
        self.assertTrue(0 < result["lower_bound"] < 1 < result["upper_bound"] < math.inf)

    def test_reciprocal_pairs_cancel_even_with_a_subnormal_quotient(self):
        tiny = math.ulp(0.)
        a, b = np.array([tiny, 1.5] * 5), np.array([1.5, tiny] * 5)
        expected_sd = (math.log(1.5) - math.log(tiny)) * math.sqrt(10. / 9.)
        for left, right in [(a, b), (b, a), (np.sort(a), np.sort(b)[::-1])]:
            bound = effects.paired_ratio_bounds(left, right)
            self.assertAlmostEqual(bound["mean_ln"], 0., places=12)
            self.assertAlmostEqual(bound["sd_ln"], expected_sd, places=11)
            self.assertAlmostEqual(bound["geometric_mean"], 1., places=12)
            self.assertAlmostEqual(bound["lower_bound"] * bound["upper_bound"], 1., places=12)

    def test_rounded_subnormal_quotients_do_not_hide_dispersion(self):
        tiny = math.ulp(0.)
        # Both quotients round to the smallest subnormal, but the log
        # ratios differ by ln(1.5). The endpoint values themselves fit.
        bound = effects.paired_ratio_bounds([tiny] * 10, [1., 1.5] * 5)
        self.assertAlmostEqual(bound["sd_ln"], .5 * math.log(1.5) * math.sqrt(10. / 9.), places=12)
        self.assertAlmostEqual(bound["mean_ln"], math.log(tiny) - .5 * math.log(1.5), places=12)
        constant = effects.paired_ratio_bounds([tiny, tiny * 2] * 5, [1., 2.] * 5)
        self.assertEqual(constant["sd_ln"], 0.)
        self.assertEqual(constant["lower_bound"], tiny)
        self.assertEqual(constant["upper_bound"], tiny)

    def test_nonpositive_small_n_and_unrepresentable_endpoints_refuse(self):
        for a, b in (
            ([1.] * 9, [1.] * 9),
            ([0.] * 10, [1.] * 10),
            ([1.] * 10, [-1.] * 10),
            ([float("nan")] * 10, [1.] * 10),
            ([1.] * 10, [1.] * 11),
            ([1e308] * 10, [1e-308] * 10),
        ):
            with self.subTest(a=a[0], b=b[0], n=len(a)), self.assertRaises(effects.EffectError):
                effects.paired_ratio_bounds(a, b)

    def test_student_table_exact_df_and_input_bounds(self):
        for df, expected in ((9, 1.833), (10, 1.812), (14, 1.761), (19, 1.729), (22, 1.717), (29, 1.699), (99, 1.660)):
            with self.subTest(df=df):
                self.assertLess(abs(effects.student_t95(df) - expected), .001)
        self.assertLess(effects.student_t95(22), 1.718)
        for df in (0, -1, True, 9., effects.MAX_DF + 1):
            with self.subTest(df=df), self.assertRaises(effects.EffectError):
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

    def test_grouped_primary_and_aa_retain_reciprocal_log_bounds(self):
        tiny = math.ulp(0.)
        a, b = np.array([tiny, 1.5] * 5), np.array([1.5, tiny] * 5)
        groups = [f"g{i // 2}" for i in range(20)]
        primary = self.compare(a.repeat(2), b.repeat(2)[:, None], effect_floor=tiny, group_ids=groups)
        controls = np.column_stack([a, b]).repeat(2, axis=0)
        aa = self.compare(np.ones(20), controls, effect_floor=tiny, group_ids=groups)
        for report in [primary["bounds"], aa["aa"]["bounds"]]:
            self.assertEqual(report["n"], 10)
            self.assertAlmostEqual(report["geometric_mean"], 1., places=12)
            self.assertAlmostEqual(report["lower_bound"] * report["upper_bound"], 1., places=12)
        json.dumps([primary, aa], allow_nan=False)

    def test_aa_threshold_is_invariant_to_clip_order_and_group_names(self):
        # With one low pair and 49 equal ones the lower log bound reduces
        # to log(4) - (1 + t) * (log(4) - log(low)) / 50.
        low = 3.279295964272605e-11
        random = np.column_stack(([low] + [4.] * 49, np.ones(50)))
        expected = math.exp(math.log(4.) - (1 + effects.student_t95(49)) * (math.log(4.) - math.log(low)) / 50)
        self.assertLess(expected, 1.02)
        for unit in ("group", "clip"):
            with self.subTest(unit=unit):
                options = {"pairing_unit": unit, "effect_floor": 1e-12}
                first = self.compare(np.ones(50), random, **options)["aa"]
                last = self.compare(np.ones(50), random[::-1], **options)["aa"]
                self.assertEqual(first["bounds"], last["bounds"])
                for aa in (first, last):
                    self.assertAlmostEqual(aa["bounds"]["lower_bound"], expected, delta=6 * math.ulp(expected))
                    self.assertFalse(aa["clears_threshold"])

    def test_multiclip_aa_decision_survives_reversing_clips_and_components(self):
        # The exact average rounds to the first float above the A/A cutoff.
        values = [9.18 - 2 * math.ulp(9.18)] + [.4 * math.ulp(9.18)] * 8
        expected = float(sum(map(Fraction, values)) / len(values))
        self.assertEqual(expected, math.nextafter(1.02, math.inf))
        groups = [f"g{i}" for i in range(10) for _ in values]
        sources = ["donor-" + group for group in groups]
        primary = np.ones(len(groups))
        arms = np.column_stack((values * 10, primary))
        for ordering in (slice(None), slice(None, None, -1)):
            with self.subTest(ordering=ordering):
                grouped = self.compare(primary, arms[ordering], group_ids=groups[ordering], effect_floor=1e-20)
                interchange = effects.compare_interchange_effects(
                    primary, arms[ordering], base_groups=groups[ordering],
                    source_groups=sources[ordering], effect_floor=1e-20,
                )
                for result in (grouped, interchange):
                    self.assertEqual(result["aa"]["pairs"]["a"], [expected] * 10)
                    self.assertEqual(result["aa"]["bounds"]["lower_bound"], expected)
                    self.assertTrue(result["aa"]["clears_threshold"])

    def test_reordering_remaining_arms_keeps_exact_cutoff_excluded(self):
        selected = math.nextafter(1.02 * 1.02, math.inf)
        rest = [9.18 - 2 * math.ulp(9.18)] + [.4 * math.ulp(9.18)] * 8
        expected = float(sum(map(Fraction, rest)) / len(rest))
        self.assertEqual(selected / expected, 1.02)
        for values in (rest, rest[::-1]):
            with self.subTest(first=values[0]):
                result = self.compare(np.ones(10), [[selected, *values]] * 10,
                                      pairing_unit="clip", effect_floor=1e-20)
                self.assertEqual(result["aa"]["pairs"]["b"], [expected] * 10)
                self.assertEqual(result["aa"]["bounds"]["lower_bound"], 1.02)
                self.assertFalse(result["aa"]["clears_threshold"])

    def test_random_mean_rounds_once_across_the_binary64_range(self):
        tiny, largest = math.ulp(0.), sys.float_info.max
        for row in ([largest] * 63, [largest, tiny, largest], [tiny, tiny * 2],
                    [1., math.nextafter(1., math.inf), tiny] * 7):
            with self.subTest(row=row):
                expected = float(sum(map(Fraction, row)) / len(row))
                result = self.compare([1., 1.], [row, row[::-1]], effect_floor=tiny)
                self.assertEqual(result["floored_effects"]["random_mean"], [expected] * 2)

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
            with self.subTest(options=options, random=random), self.assertRaises(effects.EffectError):
                self.compare(primary, random, **options)


@unittest.skipUnless(np is not None, "optional NumPy is required")
class InterchangeComparisonTests(unittest.TestCase):
    def compare(self, primary, random, **changes):
        options = {
            "effect_floor": .01,
            "base_groups": [f"base-{i:03d}" for i in range(len(primary))],
            "source_groups": [f"source-{i:03d}" for i in range(len(primary))],
        }
        options.update(changes)
        return effects.compare_interchange_effects(primary, random, **options)

    def test_disjoint_pairs_have_ten_components_and_exact_known_bound(self):
        result = self.compare([2.] * 10, [[1., 1.]] * 10)
        self.assertEqual(result["method"], "interchange")
        self.assertEqual(result["bounds"]["n"], 10)
        self.assertEqual(result["bounds"]["lower_bound"], 2.)
        self.assertEqual(result["bounds"]["upper_bound"], 2.)
        self.assertEqual(result["aa"]["bounds"]["lower_bound"], 1.)
        self.assertFalse(result["aa"]["clears_threshold"])
        self.assertEqual(result["pairing"]["unit"], "declared_group_component")
        self.assertEqual(result["pairing"]["estimand"], "geometric_mean_component_effect_ratio")
        self.assertEqual(result["pairing"]["recording_group_count"], 20)
        self.assertEqual(result["pairing"]["component_count"], 10)
        self.assertEqual(result["pairing"]["unit_sizes"], [1] * 10)
        self.assertFalse(result["group_independence_attested"])
        self.assertEqual(result["schema"], effects.SCHEMA)
        json.dumps(result, allow_nan=False)

    def test_reused_source_or_base_is_one_inference_component(self):
        for options in ({"source_groups": ["shared-source"] * 12},
                        {"base_groups": ["shared-base"] * 12}):
            with self.subTest(options=options):
                result = self.compare([2.] * 12, [[1., 1.]] * 12, **options)
                self.assertIsNone(result["bounds"])
                self.assertEqual(result["bounds_unavailable_reason"], "fewer_than_ten_inference_units")
                self.assertIsNone(result["aa"]["bounds"])
                self.assertEqual(result["pairs"], {"a": [2.], "b": [1.]})
                self.assertEqual(result["pairing"]["unit_sizes"], [12])
                graph = result["interchange_pairing"]
                self.assertEqual(graph["component_count"], 1)
                self.assertEqual(graph["recording_group_count"], 13)
                self.assertEqual(graph["components"][0]["case_indices"], list(range(12)))
                self.assertEqual(len(set(graph["case_component_ids"])), 1)

    def test_role_swaps_and_transitive_chains_join_before_aggregation(self):
        result = self.compare(
            [1., 3., 8., 5., 7.], [[1.]] * 5,
            base_groups=["a", "c", "d", "e", "x"],
            source_groups=["b", "b", "c", "f", "x"],
        )
        graph = result["interchange_pairing"]
        self.assertEqual([entry["groups"] for entry in graph["components"]],
                         [["a", "b", "c", "d"], ["e", "f"], ["x"]])
        self.assertEqual([entry["case_indices"] for entry in graph["components"]], [[0, 1, 2], [3], [4]])
        self.assertEqual(graph["case_component_ids"], ["component-00000"] * 3 + ["component-00001", "component-00002"])
        self.assertEqual(result["pairs"], {"a": [4., 5., 7.], "b": [1., 1., 1.]})
        self.assertEqual(result["pairing"]["unit_sizes"], [3, 1, 1])
        self.assertEqual(graph["recording_group_count"], 7)

    def test_component_names_are_invariant_to_case_order_and_endpoint_roles(self):
        base, source = ["z", "d", "a", "q"], ["d", "a", "b", "q"]
        graph = effects.interchange_group_components(base, source)
        permutation = [3, 2, 0, 1]
        reordered = effects.interchange_group_components(
            [source[index] for index in permutation], [base[index] for index in permutation],
        )
        self.assertEqual(reordered["case_component_ids"], [graph["case_component_ids"][index] for index in permutation])
        self.assertEqual([entry["groups"] for entry in reordered["components"]],
                         [entry["groups"] for entry in graph["components"]])

    def test_clip_mode_with_shared_endpoints_withholds_both_bounds(self):
        result = self.compare([2.] * 12, [[1., 1.]] * 12,
                              source_groups=["one-donor"] * 12, pairing_unit="clip")
        self.assertEqual(len(result["pairs"]["a"]), 12)
        self.assertIsNone(result["bounds"])
        self.assertIsNone(result["aa"]["bounds"])
        self.assertEqual(result["bounds_unavailable_reason"], "shared_base_or_source_groups_in_clip_mode")
        self.assertEqual(result["aa"]["bounds_unavailable_reason"], result["bounds_unavailable_reason"])
        unique = self.compare([2.] * 10, [[1., 1.]] * 10, pairing_unit="clip")
        self.assertEqual(unique["bounds"]["n"], 10)
        self.assertEqual(unique["bounds"]["lower_bound"], 2.)
        self.assertEqual(unique["pairing"]["unit"], "clip")

    def test_filtering_a_bridging_case_preserves_full_campaign_components(self):
        # Removing b->c leaves a->b and c->d with no shared endpoint, but
        # filtered analysis retains the full campaign's one component.
        options = {"base_groups": ["a", "b", "c", "x"],
                   "source_groups": ["b", "c", "d", "y"], "case_indices": [2, 0]}
        result = self.compare([8., 2.], [[1., 1.]] * 2, **options)
        graph = result["interchange_pairing"]
        self.assertEqual(result["pairs"], {"a": [5.], "b": [1.]})
        self.assertEqual(result["pairing"]["component_count"], 1)
        self.assertEqual(result["pairing"]["recording_group_count"], 4)
        self.assertEqual(result["pairing"]["unit_sizes"], [2])
        self.assertEqual(graph["component_scope"], "full_campaign")
        self.assertEqual(graph["component_count"], 2)
        self.assertEqual(graph["recording_group_count"], 6)
        self.assertEqual(graph["retained_component_count"], 1)
        self.assertEqual(graph["retained_recording_group_count"], 4)
        self.assertEqual(graph["retained_case_indices"], [2, 0])
        self.assertEqual(graph["retained_case_component_ids"], ["component-00000"] * 2)
        self.assertEqual(graph["case_component_ids"], ["component-00000"] * 3 + ["component-00001"])
        self.assertEqual(graph["components"][0], {"id": "component-00000", "groups": ["a", "b", "c", "d"],
                                                  "case_indices": [0, 1, 2]})
        clip = self.compare([8., 2.], [[1., 1.]] * 2, pairing_unit="clip", **options)
        self.assertEqual(clip["pairs"], {"a": [8., 2.], "b": [1., 1.]})
        self.assertIsNone(clip["bounds"])
        self.assertEqual(clip["bounds_unavailable_reason"], "shared_base_or_source_groups_in_clip_mode")

    def test_subset_indices_validate_and_explicit_full_selection_matches_default(self):
        for indices in ([], [0, 0], [0, 2], [-1, 0], [True, 1], [0., 1], "01", {0, 1}):
            with self.subTest(indices=indices), self.assertRaises(effects.EffectError):
                self.compare([2., 4.], [[1.], [1.]], case_indices=indices)
        with self.assertRaises(effects.EffectError):
            self.compare([2., 4.], [[1.], [1.]], case_indices=[0])
        default = self.compare([2., 4.], [[1.], [1.]])
        explicit = self.compare([2., 4.], [[1.], [1.]], case_indices=[0, 1])
        self.assertEqual(default, explicit)

    def test_flooring_aa_and_component_weighting_follow_known_arithmetic(self):
        primary = [.02, .4] * 10
        random = [[0., .4], [.3, 0.]] * 10
        sources = [f"donor-{i:03d}" for i in range(10) for _ in range(2)]
        result = self.compare(primary, random, source_groups=sources, effect_floor=.1)
        np.testing.assert_allclose(result["pairs"]["a"], [.25] * 10, atol=1e-15)
        np.testing.assert_allclose(result["pairs"]["b"], [.225] * 10, atol=1e-15)
        self.assertAlmostEqual(result["bounds"]["lower_bound"], 10 / 9, places=14)
        self.assertAlmostEqual(result["aa"]["bounds"]["lower_bound"], .8, places=14)
        self.assertEqual(result["floor_counts"], {"primary": 10, "random_by_arm": [10, 10], "random_total": 20})
        self.assertEqual(result["ranks"]["midrank"], [2., 3.] * 10)
        # Repeating the first component's two cases gives that component no
        # extra inference weight and cannot create more than ten units.
        indices = [0, 1] * 20 + list(range(2, 20))
        repeated = self.compare(
            [primary[index] for index in indices], [random[index] for index in indices],
            base_groups=[f"base-{index:03d}" for index in indices],
            source_groups=[sources[index] for index in indices], effect_floor=.1,
        )
        self.assertEqual(repeated["bounds"]["n"], 10)
        self.assertEqual(repeated["pairing"]["unit_sizes"][0], 40)
        self.assertAlmostEqual(repeated["bounds"]["lower_bound"], result["bounds"]["lower_bound"], places=13)

    def test_endpoint_shapes_names_counts_and_numeric_bounds_refuse(self):
        for base, source in (
            ([], []), (["a"], []), ("a", ["b"]), (["a"], "b"),
            ([""], ["b"]), (["a"], ["b" * 129]), ([True], ["b"]), (["a"], [None]),
        ):
            with self.subTest(base=base, source=source), self.assertRaises(effects.EffectError):
                effects.interchange_group_components(base, source)
        with self.assertRaises(effects.EffectError):
            self.compare([1., 2.], [[1.], [1.]], base_groups=["a"], source_groups=["b"])
        with self.assertRaises(effects.EffectError):
            self.compare([1.], [[float("nan")]])
        with self.assertRaises(effects.EffectError):
            self.compare([1.], [[1.]], pairing_unit="pair")
        with patch.object(effects, "MAX_SAMPLES", 2), self.assertRaises(effects.EffectError):
            effects.interchange_group_components(["a"] * 3, ["b"] * 3)
        with patch.object(effects, "MAX_ARRAY_BYTES", 8), self.assertRaises(effects.EffectError):
            self.compare([1., 2.], [[1.], [1.]])


if __name__ == "__main__":
    unittest.main()

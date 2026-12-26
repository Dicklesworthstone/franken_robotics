"""Leak-free pooled erasure re-probes with explicit grouped shuffle controls."""

import copy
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
    import nexar_wm_reprobe as reprobe
    import nexar_wm_factors as factors
except ImportError:
    np = reprobe = factors = None


@unittest.skipUnless(np is not None, "optional NumPy is required")
class PooledReprobeTests(unittest.TestCase):
    def setUp(self):
        self.train = np.array([[-2., -1.], [2., -1.], [-2., 1.], [2., 1.]])
        self.heldout = 2 * self.train
        self.train_y = .5 * self.train[:, 0] + self.train[:, 1]
        self.heldout_y = .5 * self.heldout[:, 0] + self.heldout[:, 1]
        self.options = {
            "u": [[2.], [1.]], "v": [[.25], [.5]], "anchor": [0., 0.], "scale": [2., 1.],
            "train_groups": ["train-a", "train-a", "train-b", "train-b"],
            "heldout_groups": ["held-a", "held-a", "held-b", "held-b"], "ridge_alpha": 0.,
            "random_controls": [{"name": "random-coordinate", "u": [[2.], [0.]], "v": [[.5], [0.]]}],
        }

    def assess(self, **changes):
        arguments = dict(
            train_latents=self.train, train_targets=self.train_y,
            heldout_latents=self.heldout, heldout_targets=self.heldout_y, **self.options,
        )
        arguments.update(changes)
        return reprobe.assess_pooled_erasure(**arguments)

    def test_planted_linear_signal_erases_on_heldout_while_random_retains_information(self):
        result = self.assess()
        self.assertEqual(result["baseline"]["effective_rank"], 2)
        self.assertEqual(result["erased"]["effective_rank"], 1)
        self.assertAlmostEqual(result["baseline"]["targets"][0]["r2"], 1., places=14)
        self.assertAlmostEqual(result["baseline"]["targets"][0]["rmse"], 0., places=13)
        self.assertAlmostEqual(result["erased"]["targets"][0]["r2"], 0., places=14)
        self.assertAlmostEqual(result["erased"]["targets"][0]["rmse"], math.sqrt(8), places=14)
        random = result["random_controls"][0]
        self.assertEqual(random["name"], "random-coordinate")
        self.assertEqual(random["effective_rank"], 1)
        self.assertAlmostEqual(random["targets"][0]["r2"], .5, places=14)
        self.assertAlmostEqual(random["targets"][0]["rmse"], 2., places=14)
        self.assertFalse(result["settings"]["validation_selection_performed"])
        self.assertEqual(result["settings"]["ridge_convention"], "population_covariance")
        self.assertFalse(result["token_level_erasure_verified"])
        self.assertIsNone(result["null"])
        self.assertEqual(result["checks"][0]["reason"], "no_group_permutation_supplied")
        self.assertNotIn("causal_verdict", result)
        json.dumps(result, allow_nan=False)

    def test_population_ridge_penalty_has_analytic_shrinkage(self):
        result = self.assess(ridge_alpha=1.)
        # Standardized train covariance is I, so lambda=1 halves the OLS
        # coefficients. On this held-out grid the resulting R² is 1 - 1/4.
        self.assertAlmostEqual(result["baseline"]["targets"][0]["r2"], .75, places=14)
        self.assertAlmostEqual(result["baseline"]["targets"][0]["rmse"], math.sqrt(2), places=14)

    def test_fitted_leace_and_random_factors_are_accepted_without_reinterpretation(self):
        fitted = factors.fit_intervention_factors(self.train, self.train_y, ridge_alpha=0., random_controls=3, seed=5)
        controls = [{key: arm[key] for key in ("name", "u", "v")} for arm in fitted["random_controls"]]
        result = self.assess(u=fitted["u"], v=fitted["v"], anchor=fitted["anchor"], scale=fitted["scale"], random_controls=controls)
        self.assertAlmostEqual(result["baseline"]["targets"][0]["r2"], 1., places=13)
        self.assertAlmostEqual(result["erased"]["targets"][0]["r2"], 0., places=13)
        self.assertEqual(len(result["random_controls"]), 3)
        self.assertTrue(any(arm["targets"][0]["r2"] > .2 for arm in result["random_controls"]))

    def test_fixed_normalization_respects_raw_translation_and_feature_units(self):
        original = self.assess(random_controls=())
        shift, units = np.array([7., -3.]), np.array([3., .25])
        shifted = self.assess(
            train_latents=(self.train + shift) * units, heldout_latents=(self.heldout + shift) * units,
            anchor=shift * units, scale=np.array(self.options["scale"]) * units,
            u=np.asarray(self.options["u"]) * units[:, None],
            v=np.asarray(self.options["v"]) / units[:, None], random_controls=(),
        )
        for arm in ("baseline", "erased"):
            self.assertAlmostEqual(shifted[arm]["targets"][0]["r2"], original[arm]["targets"][0]["r2"], places=13)
            self.assertAlmostEqual(shifted[arm]["targets"][0]["rmse"], original[arm]["targets"][0]["rmse"], places=13)

    def test_rounded_label_midpoints_cannot_turn_residual_signal_into_a_pass(self):
        # Group rotation makes the null orthogonal to both coordinates.
        # Only erasing the first coordinate removes the signal.
        x = np.array([[-1., -1.], [-1., 1.], [1., -1.], [1., 1.]])
        low = np.array([-1., 1., 2.**53, -1e308, -math.ulp(0.)])
        high = np.array([1., math.nextafter(1., 2.), 2.**53 + 2., 1e308, math.ulp(0.)])
        labels = np.stack((low, low, high, high))
        groups = ["a", "b", "c", "d"]
        for erase in (0, 1):
            factor = np.eye(2)[:, [erase]]
            control = np.eye(2)[:, [1 - erase]]
            result = self.assess(
                train_latents=x, train_targets=labels, heldout_latents=x, heldout_targets=labels,
                train_groups=groups, heldout_groups=["w", "x", "y", "z"], scale=[1., 1.],
                shuffle_group_permutation=dict(zip(groups, groups[1:] + groups[:1], strict=True)),
                u=factor, v=factor, random_controls=[{"name": "other", "u": control, "v": control}],
            )
            for index, radius in enumerate((1., math.ulp(1.) / 2, 1., 1e308, math.ulp(0.))):
                with self.subTest(erase=erase, index=index):
                    for arm, expected in [(result["baseline"], 1.), (result["null"], 0.),
                                          (result["erased"], float(erase)),
                                          (result["random_controls"][0], float(1 - erase))]:
                        score = arm["targets"][index]
                        self.assertAlmostEqual(score["r2"], expected, places=13)
                        self.assertAlmostEqual(score["rmse"] / radius, 1. - expected, places=13)
                    check = result["checks"][index]
                    self.assertIs(check["null_control_passed"], True)
                    self.assertEqual(check["status"], "pass" if erase == 0 else "fail")
                    self.assertAlmostEqual(check["threshold"], .02, places=13)
            json.dumps(result, allow_nan=False)

    def test_pooled_probe_retains_between_float_feature_center_at_fixed_ridge(self):
        a, b = 2.**53, 2.**53 + 2.
        for left, right in ((a, b), (b, a)):
            x = [[left], [left], [right], [right]]
            y = [-1., -1., 1., 1.]
            result = self.assess(
                train_latents=x, train_targets=y, heldout_latents=x, heldout_targets=y,
                u=[[1.]], v=[[1.]], anchor=[0.], scale=[1.], random_controls=[], ridge_alpha=1.,
            )
            self.assertEqual(result["baseline"]["effective_rank"], 1)
            self.assertAlmostEqual(result["baseline"]["targets"][0]["r2"], .75)
            self.assertAlmostEqual(result["baseline"]["targets"][0]["rmse"], .5)
            self.assertEqual(result["erased"]["targets"][0]["r2"], 0.)

    def test_heldout_features_and_labels_never_change_refitted_coefficients(self):
        fitted_models = []
        real_fit = reprobe._ridge_weights

        def record(decomposition, targets, ridge_alpha, cutoff):
            self.assertEqual(targets.shape[0], len(self.train))
            result = real_fit(decomposition, targets, ridge_alpha, cutoff)
            fitted_models.append(result[0].copy())
            return result

        with patch.object(reprobe, "_ridge_weights", record):
            first = self.assess()
            second = self.assess(heldout_latents=self.heldout * 17 + 3, heldout_targets=self.heldout_y * 9 - 5)
        self.assertEqual(len(fitted_models), 6)
        for before, after in zip(fitted_models[:3], fitted_models[3:], strict=True):
            np.testing.assert_array_equal(before, after)
        self.assertNotEqual(first["baseline"]["targets"], second["baseline"]["targets"])

    def test_group_overlap_refuses_before_any_decomposition(self):
        with patch.object(np.linalg, "svd") as decomposition:
            with self.assertRaisesRegex(reprobe.ReprobeError, "overlap"):
                self.assess(heldout_groups=["train-a"] * 4)
            decomposition.assert_not_called()

    def test_all_erased_roundoff_is_not_restandardized_or_inverted(self):
        training = np.array([[-2.], [-1.], [1.], [2.]])
        heldout = np.array([[-3.], [3.]])
        result = reprobe.assess_pooled_erasure(
            training, training[:, 0], heldout, heldout[:, 0],
            u=[[1.]], v=[[1. - 1e-15]], anchor=[0.], scale=[1.],
            train_groups=["a", "a", "b", "b"], heldout_groups=["c", "d"], ridge_alpha=0.,
        )
        self.assertEqual(result["baseline"]["effective_rank"], 1)
        self.assertEqual(result["erased"]["effective_rank"], 0)
        self.assertAlmostEqual(result["baseline"]["targets"][0]["r2"], 1., places=14)
        self.assertEqual(result["erased"]["targets"][0]["r2"], 0.)
        self.assertGreater(result["settings"]["svd_cutoff"], 1e-10)

    def test_heldout_scores_preserve_units_per_column_and_row_order(self):
        # Predict the low endpoint of each equally weighted pair. The
        # residual sum of squares is twice the centered sum in each column.
        steps = np.array([math.ulp(0.), 1., 1e308, math.ulp(1.)])
        low = np.array([0., 0., 0., 1.])
        high = low + steps
        for order in ([low, high, high, low], [high, low, high, low]):
            result = self.assess(train_targets=np.tile(low, (4, 1)), heldout_targets=order)
            for arm in [result["baseline"], result["erased"], *result["random_controls"]]:
                for score, step in zip(arm["targets"], steps, strict=True):
                    self.assertEqual(score["r2"], -1.)
                    self.assertIsNone(score["r2_unavailable_reason"])
                    self.assertEqual(score["rmse"], float(step) * math.sqrt(.5))
            json.dumps(result, allow_nan=False)

    def test_extreme_opposite_errors_are_scored_only_if_the_result_fits(self):
        # One error of 2e308 across four rows has finite RMS 1e308.
        train = np.full(4, 1e308)
        result = self.assess(train_targets=train, heldout_targets=[-1e308, 1e308, 1e308, 1e308])
        score = result["baseline"]["targets"][0]
        self.assertEqual(score["rmse"], 1e308)
        self.assertAlmostEqual(score["r2"], -1. / 3.)
        with self.assertRaises(reprobe.ReprobeError):
            self.assess(train_targets=train, heldout_targets=-train)
        with self.assertRaises(reprobe.ReprobeError):
            self.assess(train_targets=train, heldout_targets=[0., math.ulp(0.)] * 2)

    def test_cancelled_intercept_preserves_tiny_heldout_errors(self):
        # The training mean is 1. On the low endpoint the prediction is
        # exactly zero. Subtracting 1 from each tiny target would hide it.
        center, centered = reprobe._training_targets(np.array([[0.], [0.], [2.], [2.]]))
        prediction = np.repeat(centered[:1], 4, axis=0)
        tiny = math.ulp(0.)
        for step in (1., 1e-20, tiny):
            score, = reprobe._scores(np.array([[-step], [step]] * 2), prediction, center)
            self.assertEqual(score["r2"], 0.)
            self.assertEqual(score["rmse"], step)
        # One perfectly predicted large label must not flush the error in
        # a different row. The RMS rounds up from tiny / sqrt(2).
        zero, _ = reprobe._training_targets(np.zeros((2, 1)))
        score, = reprobe._scores(np.array([[1e308], [tiny]]), np.array([[1e308], [0.]]), zero)
        self.assertEqual(score["rmse"], tiny)

    def test_unrepresentable_prediction_refuses_even_if_its_error_fits(self):
        # Extrapolation gives +/-2e308. A finite error against +/-1e308
        # must not make those predictions valid.
        labels = [-1e308, 1e308, -1e308, 1e308]
        with self.assertRaises(reprobe.ReprobeError):
            self.assess(train_targets=labels, heldout_targets=labels)

    def test_constant_heldout_targets_have_rmse_but_undefined_r2(self):
        result = self.assess(heldout_targets=np.ones(4))
        self.assertIsNone(result["baseline"]["targets"][0]["r2"])
        self.assertEqual(result["baseline"]["targets"][0]["r2_unavailable_reason"], "constant_heldout_target")
        self.assertAlmostEqual(result["baseline"]["targets"][0]["rmse"], 3., places=13)
        self.assertAlmostEqual(result["erased"]["targets"][0]["rmse"], 1., places=13)
        self.assertEqual(result["checks"][0]["status"], "unavailable")
        self.assertEqual(result["checks"][0]["reason"], "constant_heldout_target")

    def test_explicit_group_null_preserves_rows_and_literal_negative_threshold(self):
        mapping = {"train-a": "train-b", "train-b": "train-a"}
        result = self.assess(shuffle_group_permutation=mapping)
        self.assertEqual(result["shuffle"]["row_permutation"], [2, 3, 0, 1])
        self.assertEqual(result["shuffle"]["group_mapping"], mapping)
        self.assertEqual(result["shuffle"]["moved_groups"], 2)
        self.assertEqual(result["shuffle"]["changed_target_columns"], [True])
        # The shuffled model learns .5*x0 - x1, giving R²=-1 on this heldout
        # grid. The literal null+.02 diagnostic fails even for proper erasure.
        self.assertAlmostEqual(result["null"]["targets"][0]["r2"], -1., places=13)
        check = result["checks"][0]
        self.assertTrue(check["null_control_passed"])
        self.assertAlmostEqual(check["threshold"], -.98, places=13)
        self.assertEqual(check["status"], "fail")
        self.assertFalse(check["passed"])
        self.assertFalse(result["shuffle_exchangeability_attested"])

    def test_positive_null_cannot_relax_erasure_check(self):
        result = self.assess(
            heldout_latents=[[-4., 0.], [4., 0.]], heldout_targets=[-2., 2.],
            heldout_groups=["held-a", "held-b"],
            shuffle_group_permutation={"train-a": "train-b", "train-b": "train-a"},
        )
        self.assertAlmostEqual(result["null"]["targets"][0]["r2"], 1., places=13)
        check = result["checks"][0]
        self.assertFalse(check["null_control_passed"])
        self.assertEqual(check["status"], "unavailable")
        self.assertEqual(check["reason"], "shuffled_null_exceeds_limit")
        self.assertIsNone(check["threshold"])
        self.assertIsNone(check["passed"])

    def test_unchanged_joint_target_column_has_no_null_claim(self):
        train_y = np.column_stack((self.train_y, .5 * self.train[:, 0]))
        heldout_y = np.column_stack((self.heldout_y, .5 * self.heldout[:, 0]))
        result = self.assess(
            train_targets=train_y, heldout_targets=heldout_y,
            shuffle_group_permutation={"train-a": "train-b", "train-b": "train-a"},
        )
        self.assertEqual(result["shuffle"]["changed_target_columns"], [True, False])
        self.assertEqual(result["checks"][1]["status"], "unavailable")
        self.assertEqual(result["checks"][1]["reason"], "shuffled_targets_unchanged")
        unchanged = self.assess(
            train_targets=train_y[:, 1], heldout_targets=heldout_y[:, 1],
            shuffle_group_permutation={"train-a": "train-b", "train-b": "train-a"},
        )
        self.assertFalse(unchanged["shuffle"]["available"])
        self.assertIsNone(unchanged["null"])

    def test_equal_size_strata_support_unequal_group_sizes_without_losing_rows(self):
        result = self.assess(
            train_latents=np.arange(12, dtype=float).reshape(6, 2),
            train_targets=np.arange(6, dtype=float), train_groups=["a", "b", "b", "c", "d", "d"],
            shuffle_group_permutation={"a": "c", "c": "a", "b": "d", "d": "b"},
        )
        self.assertEqual(result["shuffle"]["row_permutation"], [3, 4, 5, 0, 1, 2])
        self.assertEqual(sorted(result["shuffle"]["row_permutation"]), list(range(6)))
        self.assertEqual(result["split"]["train_rows"], 6)

    def test_invalid_incomplete_nonbijective_fixed_and_unequal_maps_refuse(self):
        mappings = [
            {}, {"train-a": "train-b"}, {"train-a": "train-b", "train-b": "train-b"},
            {"train-a": "train-a", "train-b": "train-b"},
            {"train-a": "missing", "train-b": "train-a"},
        ]
        for mapping in mappings:
            with self.subTest(mapping=mapping):
                with self.assertRaises(reprobe.ReprobeError):
                    self.assess(shuffle_group_permutation=mapping)
        with self.assertRaisesRegex(reprobe.ReprobeError, "equal-size"):
            self.assess(
                train_groups=["train-a", "train-b", "train-b", "train-b"],
                shuffle_group_permutation={"train-a": "train-b", "train-b": "train-a"},
            )

    def test_deadline_callback_surrounds_each_refit_and_propagates(self):
        calls = []

        def checkpoint():
            calls.append(len(calls))
            if len(calls) == 10:
                raise TimeoutError("planted stage deadline")

        with self.assertRaisesRegex(TimeoutError, "planted stage deadline"):
            self.assess(checkpoint=checkpoint)
        self.assertEqual(len(calls), 10)

    def test_bounds_shapes_finiteness_and_settings_refuse(self):
        controls = self.options["random_controls"]
        cases = [
            {"ridge_alpha": -1.}, {"ridge_alpha": float("inf")}, {"ridge_alpha": True},
            {"rank_rtol": 0.}, {"scale": [0., 1.]}, {"anchor": [[0.], [0.]]},
            {"anchor": [[0.], [0., 1.]]}, {"v": [[1.]]},
            {"train_targets": [1., 2.]}, {"heldout_targets": [float("nan")] * 4},
            {"train_latents": np.ones((2, factors.MAX_FEATURES + 1))},
            {"random_controls": controls * 65},
            {"random_controls": controls * 2}, {"checkpoint": False},
        ]
        for case in cases:
            with self.subTest(case=list(case)):
                with self.assertRaises(reprobe.ReprobeError):
                    self.assess(**case)
        with patch.object(factors, "MAX_ARRAY_BYTES", 8):
            with self.assertRaises(reprobe.ReprobeError):
                self.assess()

    def test_inputs_and_mapping_remain_unchanged(self):
        options = copy.deepcopy(self.options)
        mapping = {"train-a": "train-b", "train-b": "train-a"}
        before_train, before_y = self.train.copy(), self.train_y.copy()
        first = self.assess(shuffle_group_permutation=mapping)
        second = self.assess(shuffle_group_permutation=mapping)
        self.assertEqual(first, second)
        self.assertEqual(options, self.options)
        self.assertEqual(mapping, {"train-a": "train-b", "train-b": "train-a"})
        np.testing.assert_array_equal(self.train, before_train)
        np.testing.assert_array_equal(self.train_y, before_y)

    def test_ridge_weights_survive_extreme_singular_values_and_large_alpha(self):
        # 1. Large singular values (s ~ 3.16e160): s^2 would overflow without scaling.
        large = reprobe.assess_pooled_erasure(
            train_latents=[[1e60, 0.0], [-1e60, 0.0], [2e60, 1.0], [-2e60, -1.0]],
            train_targets=[1.0, -1.0, 2.0, -2.0],
            heldout_latents=[[3e60, 0.5], [-3e60, -0.5]],
            heldout_targets=[3.0, -3.0],
            u=[[0.0], [1.0]],
            v=[[0.0], [1.0]],
            anchor=[0.0, 0.0],
            scale=[1e-100, 1.0],
            train_groups=["g1", "g1", "g2", "g2"],
            heldout_groups=["h1", "h1"],
            ridge_alpha=1e-6,
        )
        self.assertAlmostEqual(large["baseline"]["targets"][0]["r2"], 1.0)
        self.assertAlmostEqual(large["erased"]["targets"][0]["r2"], 1.0)

        # 2. Small singular values with zero ridge (s ~ 3.16e-165): s^2 would underflow to 0.
        tiny = reprobe.assess_pooled_erasure(
            train_latents=[[1e-165, 0.0], [-1e-165, 0.0], [2e-165, 0.0], [-2e-165, 0.0]],
            train_targets=[1.0, -1.0, 2.0, -2.0],
            heldout_latents=[[3e-165, 0.0], [-3e-165, 0.0]],
            heldout_targets=[3.0, -3.0],
            u=[[0.0], [1.0]],
            v=[[0.0], [1.0]],
            anchor=[0.0, 0.0],
            scale=[1.0, 1.0],
            train_groups=["g1", "g1", "g2", "g2"],
            heldout_groups=["h1", "h1"],
            ridge_alpha=0.0,
            rank_rtol=1e-200,
        )
        self.assertAlmostEqual(tiny["baseline"]["targets"][0]["r2"], 1.0)

        # 3. Extreme finite ridge_alpha (count * ridge_alpha would overflow): shrinks smoothly to mean.
        heavy = self.assess(ridge_alpha=1e308)
        self.assertAlmostEqual(heavy["baseline"]["targets"][0]["r2"], 0.0)

        # 4. Negative control: genuinely non-finite 1/s (subnormal singular value at alpha=0) refuses.
        with self.assertRaisesRegex(reprobe.ReprobeError, "finite"):
            reprobe._ridge_filter(np.array([1e-320]), 4, 0.0)


if __name__ == "__main__":
    unittest.main()

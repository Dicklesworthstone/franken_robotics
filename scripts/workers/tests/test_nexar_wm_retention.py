"""Known answers and refusal paths for frozen-readout retention diagnostics."""

import copy
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))

try:
    import numpy as np
except ImportError:
    np = None

if np is not None:
    import nexar_wm_retention as retention


@unittest.skipUnless(np is not None, "optional NumPy is required")
class ProbeRetentionTests(unittest.TestCase):
    def setUp(self):
        self.train = np.asarray([[-2., 7.], [-1., 7.], [1., 7.], [2., 7.]])
        self.targets = 2 * self.train[:, :1] + 3
        self.heldout = np.asarray([[-3., 7.], [0., 7.], [3., 7.]])
        self.heldout_targets = 2 * self.heldout[:, :1] + 3
        erased = self.heldout.copy()
        erased[:, 0] = 0
        reversed_code = self.heldout.copy()
        reversed_code[:, 0] *= -1
        self.edited = np.stack([self.heldout, erased, reversed_code], axis=1)
        self.settings = {"train_groups": ["a", "a", "b", "b"],
                         "heldout_groups": ["c", "d", "c"], "ridge_alpha": 0.,
                         "arm_names": ["primary", "erased", "reversed"]}

    def assess(self, **changes):
        arguments = {"train_latents": self.train, "train_targets": self.targets,
                     "heldout_latents": self.heldout, "heldout_targets": self.heldout_targets,
                     "edited_heldout_latents": self.edited, **self.settings, **changes}
        return retention.assess_probe_retention(**arguments)

    def test_recovered_lost_and_reversed_code_known_answers_are_not_clamped(self):
        result = self.assess()
        self.assertEqual(result["schema"], "frob.wm.probe-retention/1")
        self.assertAlmostEqual(result["baseline"]["targets"][0]["r2"], 1.)
        self.assertAlmostEqual(result["baseline"]["targets"][0]["rmse"], 0.)
        expected = [(1., 0.), (0., np.sqrt(24.)), (-3., np.sqrt(96.))]
        for arm, (r2, rmse) in zip(result["arms"], expected, strict=True):
            score = arm["targets"][0]
            self.assertAlmostEqual(score["r2"], r2)
            self.assertAlmostEqual(score["rmse"], rmse)
            self.assertAlmostEqual(score["retention_ratio"], r2)
            self.assertIsNone(score["retention_ratio_unavailable_reason"])
        self.assertIsNone(result["self_repair_verdict"])
        self.assertIsNone(result["causal_use_verdict"])
        self.assertFalse(result["downstream_order_attested"])
        self.assertFalse(result["edited_checkpoint_taps_verified"])
        self.assertEqual(json.loads(json.dumps(result, allow_nan=False)), result)

    def test_population_normalization_uses_only_train_rows_and_records_constant_features(self):
        result = self.assess()
        normalization = result["fit"]["normalization"]
        np.testing.assert_array_equal(normalization["mean"], [0., 7.])
        np.testing.assert_allclose(normalization["scale"], [np.sqrt(2.5), 1.])
        self.assertEqual(normalization["constant_feature_indices"], [1])
        self.assertEqual(normalization["variance_convention"], "population")
        self.assertEqual(result["fit"]["effective_rank"], 1)
        self.assertEqual(result["split"]["train_groups"], 2)
        self.assertEqual(result["split"]["heldout_groups"], 2)
        self.assertEqual(result["split"]["heldout_rows"], 3)
        self.assertNotIn("coefficients", result["fit"])

    def test_ridge_is_added_to_population_covariance(self):
        # Train z has population variance1. Alpha1 halves its coefficient;
        # predictions are x+3 while the target is2x+3, hence R²=.75.
        result = self.assess(ridge_alpha=1.)
        self.assertAlmostEqual(result["baseline"]["targets"][0]["r2"], .75)
        self.assertAlmostEqual(result["baseline"]["targets"][0]["rmse"], np.sqrt(6.))
        self.assertAlmostEqual(result["arms"][0]["targets"][0]["retention_ratio"], 1.)

    def test_coefficients_are_fit_once_and_frozen_across_all_arms(self):
        with patch.object(retention, "_ridge_weights", wraps=retention._ridge_weights) as weights:
            result = self.assess()
        self.assertEqual(weights.call_count, 1)
        self.assertEqual(result["fit"]["readout_count"], 1)
        # Refitting on the reversed arm could restore R²1; the frozen readout
        # correctly keeps R²-3 and does not claim loss of every possible code.
        self.assertAlmostEqual(result["arms"][2]["targets"][0]["r2"], -3.)

    def test_heldout_features_targets_and_edits_cannot_change_fitted_coefficients(self):
        fitted = []
        original = retention._ridge_weights

        def capture_weights(*args):
            value = original(*args)
            fitted.append(value[0].copy())
            return value

        with patch.object(retention, "_ridge_weights", side_effect=capture_weights):
            first = self.assess()
            second = self.assess(heldout_latents=self.heldout + 1000.,
                                 heldout_targets=self.heldout_targets * -17. + 8.,
                                 edited_heldout_latents=self.edited * 21. + 50.)
        np.testing.assert_array_equal(fitted[0], fitted[1])
        self.assertEqual(first["fit"], second["fit"])
        self.assertNotEqual(first["baseline"], second["baseline"])

    def test_readout_scores_survive_extreme_units_without_changing_the_fit(self):
        train = np.zeros_like(self.targets)
        for u in (1., 1e308, float.fromhex("0x1p-1074")):
            result = self.assess(train_targets=train, heldout_targets=[u, -u, 0.])
            for arm in [result["baseline"], *result["arms"]]:
                score = arm["targets"][0]
                self.assertEqual(score["r2"], 0.)
                self.assertEqual(score["rmse"], u * float(np.sqrt(2. / 3.)))
            for arm in result["arms"]:
                self.assertIsNone(arm["targets"][0]["retention_ratio"])
            json.dumps(result, allow_nan=False)

    def test_adjacent_labels_preserve_frozen_and_refitted_scores_and_negative_ratios(self):
        x = np.array([[-1.], [-1.], [1.], [1.]])
        y = np.where(x < 0, 1., np.nextafter(1., 2.))
        edits = np.stack([x, -x], axis=1)
        result = self.assess(
            train_latents=x, train_targets=y, heldout_latents=x, heldout_targets=y,
            heldout_groups=["c", "c", "d", "d"], arm_names=["identity", "reversed"],
            edited_train_latents=edits, edited_heldout_latents=edits,
        )
        self.assertEqual(result["baseline"]["targets"][0]["r2"], 1.)
        for arm, expected in zip([*result["arms"], *result["refitted"]["arms"]], (1., -3., 1., 1.), strict=True):
            score = arm["targets"][0]
            self.assertAlmostEqual(score["r2"], expected, places=13)
            self.assertAlmostEqual(score["retention_ratio"], expected, places=13)
            self.assertAlmostEqual(score["rmse"] / np.spacing(1.), float(expected < 0), places=13)
        json.dumps(result, allow_nan=False)

    def test_frozen_and_refitted_centers_keep_original_scale_across_offsets(self):
        y = np.array([-1., -1., 1., 1.])
        centered = y[:, None] + 1.
        shifted = centered + 2.**53
        for x, edit in ((shifted, shifted), (centered, shifted), (shifted, centered)):
            result = self.assess(
                train_latents=x, train_targets=y, heldout_latents=x, heldout_targets=y,
                heldout_groups=["c", "c", "d", "d"], arm_names=["primary"], ridge_alpha=1.,
                edited_train_latents=edit[:, None, :], edited_heldout_latents=edit[:, None, :],
            )
            self.assertEqual(result["fit"]["normalization"]["scale"], [1.])
            for arm in (result["baseline"], result["refitted"]["arms"][0]):
                self.assertAlmostEqual(arm["targets"][0]["r2"], .75, places=14)
                self.assertAlmostEqual(arm["targets"][0]["rmse"], .5, places=14)
            self.assertAlmostEqual(result["refitted"]["arms"][0]["targets"][0]["retention_ratio"], 1.)
            if x is edit:
                self.assertEqual(result["arms"][0]["targets"][0]["retention_ratio"], 1.)
            else:
                self.assertLess(result["arms"][0]["targets"][0]["r2"], 0.)

    def test_constant_heldout_target_has_explicit_unavailable_r2_and_ratio(self):
        result = self.assess(heldout_targets=np.full((3, 1), 3.))
        baseline = result["baseline"]["targets"][0]
        self.assertIsNone(baseline["r2"])
        self.assertEqual(baseline["r2_unavailable_reason"], "constant_heldout_target")
        for arm in result["arms"]:
            score = arm["targets"][0]
            self.assertIsNone(score["retention_ratio"])
            self.assertEqual(score["retention_ratio_unavailable_reason"], "baseline_r2_unavailable")
            self.assertIsInstance(score["rmse"], float)

    def test_negative_baseline_never_produces_a_misleading_positive_ratio(self):
        result = self.assess(heldout_targets=6. - self.heldout_targets)
        self.assertAlmostEqual(result["baseline"]["targets"][0]["r2"], -3.)
        self.assertAlmostEqual(result["arms"][2]["targets"][0]["r2"], 1.)
        for arm in result["arms"]:
            self.assertIsNone(arm["targets"][0]["retention_ratio"])
            self.assertEqual(arm["targets"][0]["retention_ratio_unavailable_reason"],
                             "nonpositive_or_nonfinite_baseline_r2")

    def test_zero_baseline_and_all_constant_features_are_explicit(self):
        train = np.full((4, 2), 7.)
        heldout = np.full((3, 2), 7.)
        result = self.assess(train_latents=train, heldout_latents=heldout,
                             edited_heldout_latents=np.stack([heldout] * 3, axis=1))
        self.assertEqual(result["fit"]["effective_rank"], 0)
        self.assertEqual(result["fit"]["normalization"]["scale"], [1., 1.])
        self.assertEqual(result["baseline"]["targets"][0]["r2"], 0.)
        self.assertIsNone(result["arms"][0]["targets"][0]["retention_ratio"])

    def test_targets_have_independent_unavailability(self):
        train_labels = np.column_stack([self.targets[:, 0], np.ones(4)])
        heldout_labels = np.column_stack([self.heldout_targets[:, 0], np.ones(3)])
        result = self.assess(train_targets=train_labels, heldout_targets=heldout_labels)
        primary = result["arms"][0]["targets"]
        self.assertAlmostEqual(primary[0]["retention_ratio"], 1.)
        self.assertIsNone(primary[1]["retention_ratio"])
        self.assertEqual(primary[1]["rmse"], 0.)

    def test_vector_targets_and_noncontiguous_inputs_preserve_results(self):
        train = np.asfortranarray(self.train)
        heldout = np.asfortranarray(self.heldout)
        edited = np.asfortranarray(self.edited)
        result = self.assess(train_latents=train, heldout_latents=heldout,
                             train_targets=self.targets[:, 0], heldout_targets=self.heldout_targets[:, 0],
                             edited_heldout_latents=edited)
        self.assertEqual(result, self.assess())

    def test_large_finite_features_use_scaled_standard_deviation(self):
        train, heldout, edited = self.train.copy(), self.heldout.copy(), self.edited.copy()
        train[:, 0] *= 1e160
        heldout[:, 0] *= 1e160
        edited[:, :, 0] *= 1e160
        result = self.assess(train_latents=train, heldout_latents=heldout, edited_heldout_latents=edited)
        self.assertAlmostEqual(result["baseline"]["targets"][0]["r2"], 1.)
        self.assertAlmostEqual(result["fit"]["normalization"]["scale"][0] / 1e160, np.sqrt(2.5))

    def test_opposing_large_features_have_a_finite_train_center_and_scale(self):
        x = np.array([[-1e308], [-1e308], [1e308], [1e308]])
        y = np.sign(x)
        result = self.assess(
            train_latents=x, train_targets=y, heldout_latents=x, heldout_targets=y,
            heldout_groups=["c", "c", "d", "d"], arm_names=["identity"],
            edited_train_latents=x[:, None, :], edited_heldout_latents=x[:, None, :],
        )
        self.assertEqual(result["fit"]["normalization"]["scale"], [1e308])
        self.assertEqual(result["fit"]["normalization"]["mean"], [0.])
        for arm in (result["baseline"], result["arms"][0], result["refitted"]["arms"][0]):
            self.assertAlmostEqual(arm["targets"][0]["r2"], 1.)

    def test_large_finite_ridge_alpha_does_not_overflow_denominator(self):
        result = retention.assess_probe_retention(
            train_latents=[[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]],
            train_targets=[1.0, -1.0, 2.0, -2.0],
            heldout_latents=[[1.0, 0.0], [-1.0, 0.0]],
            heldout_targets=[1.0, -1.0],
            edited_heldout_latents=[[[1.0, 0.0]], [[-1.0, 0.0]]],
            train_groups=["g1", "g1", "g2", "g2"],
            heldout_groups=["h1", "h1"],
            ridge_alpha=1e308,
            arm_names=["primary"],
        )
        self.assertAlmostEqual(result["baseline"]["targets"][0]["r2"], 0.0)
        self.assertAlmostEqual(result["arms"][0]["targets"][0]["r2"], 0.0)

    def test_train_and_heldout_group_overlap_is_rejected(self):
        with self.assertRaisesRegex(retention.RetentionError, "overlap"):
            self.assess(heldout_groups=["a", "d", "c"])
        for groups in (["c"], ["c", True, "d"], ["c", "", "d"]):
            with self.subTest(groups=groups), self.assertRaises(retention.RetentionError):
                self.assess(heldout_groups=groups)

    def test_arm_names_require_matching_unique_bounded_names(self):
        for names in (["primary", "PRIMARY", "random"], ["primary", "", "random"],
                      ["primary", True, "random"], ["primary", "x" * 129, "random"],
                      [], ["primary"], [str(i) for i in range(66)]):
            with self.subTest(names=names), self.assertRaises(retention.RetentionError):
                self.assess(arm_names=names)

    def test_settings_reject_bool_negative_nonfinite_and_invalid_rank(self):
        for changes in ({"ridge_alpha": True}, {"ridge_alpha": -1.}, {"ridge_alpha": float("nan")},
                        {"ridge_alpha": float("inf")}, {"rank_rtol": 0.}, {"rank_rtol": 1.},
                        {"rank_rtol": True}, {"rank_rtol": float("nan")}):
            with self.subTest(changes=changes), self.assertRaises(retention.RetentionError):
                self.assess(**changes)

    def test_nonfinite_unsupported_and_mismatched_inputs_are_rejected(self):
        for changes in ({"train_latents": self.train + np.nan},
                        {"edited_heldout_latents": self.edited + np.inf},
                        {"heldout_targets": self.heldout_targets.astype(bool)},
                        {"edited_heldout_latents": self.edited.astype(complex)},
                        {"edited_heldout_latents": self.edited[:2]},
                        {"edited_heldout_latents": self.edited[:, :, :1]},
                        {"train_latents": self.train[:1]}, {"train_targets": self.targets[:2]},
                        {"heldout_latents": self.heldout[:, :1]}):
            with self.subTest(changes=list(changes)), self.assertRaises(retention.RetentionError):
                self.assess(**changes)

    def test_byte_and_work_admission_precede_numeric_copies_and_decomposition(self):
        for setting in ("MAX_INPUT_BYTES", "MAX_DENSE_WORK"):
            with self.subTest(setting=setting), patch.object(retention, setting, 1):
                with patch.object(retention, "_finite_copy") as copies, patch.object(retention, "_svd") as svd:
                    with self.assertRaises(retention.RetentionError):
                        self.assess()
                    copies.assert_not_called()
                    svd.assert_not_called()

    def test_cooperative_cancellation_propagates_after_input_validation(self):
        class Cancelled(RuntimeError):
            pass
        calls = []

        def checkpoint():
            calls.append(1)
            if len(calls) == 8:
                raise Cancelled("cancel")

        with self.assertRaises(Cancelled):
            self.assess(checkpoint=checkpoint)
        self.assertEqual(len(calls), 8)
        with self.assertRaisesRegex(retention.RetentionError, "checkpoint"):
            self.assess(checkpoint=False)

    def test_input_arrays_and_group_lists_are_not_modified(self):
        arrays = [self.train, self.targets, self.heldout, self.heldout_targets, self.edited]
        before = [array.copy() for array in arrays]
        settings = copy.deepcopy(self.settings)
        self.assess()
        for original, observed in zip(before, arrays, strict=True):
            np.testing.assert_array_equal(original, observed)
        self.assertEqual(settings, self.settings)

    def test_edited_training_refit_recovers_changed_codes_that_frozen_probe_misses(self):
        reencoded_train = np.column_stack([np.zeros(4), self.train[:, 0]])
        reencoded_heldout = np.column_stack([np.zeros(3), self.heldout[:, 0]])
        erased_train, reversed_train = self.train.copy(), self.train.copy()
        erased_train[:, 0] = 0.
        reversed_train[:, 0] *= -1
        edited_train = np.stack([reencoded_train, erased_train, reversed_train], axis=1)
        edited_heldout = self.edited.copy()
        edited_heldout[:, 0] = reencoded_heldout
        result = self.assess(edited_train_latents=edited_train, edited_heldout_latents=edited_heldout)
        self.assertAlmostEqual(result["arms"][0]["targets"][0]["r2"], 0.)
        self.assertAlmostEqual(result["arms"][2]["targets"][0]["r2"], -3.)
        refitted = result["refitted"]
        for index, expected in enumerate([1., 0., 1.]):
            self.assertAlmostEqual(refitted["arms"][index]["targets"][0]["r2"], expected)
            self.assertAlmostEqual(refitted["arms"][index]["targets"][0]["retention_ratio"], expected)
        self.assertEqual([arm["effective_rank"] for arm in refitted["arms"]], [1, 0, 1])
        self.assertEqual(refitted["normalization_source"], "natural_training_rows_only")
        self.assertEqual(refitted["rank_cutoff_source"], "natural_training_decomposition")
        self.assertEqual(refitted["singular_value_cutoff"], result["fit"]["singular_value_cutoff"])
        self.assertFalse(refitted["edited_training_checkpoint_taps_verified"])
        self.assertIsNone(result["self_repair_verdict"])
        self.assertIsNone(result["causal_use_verdict"])
        json.dumps(result, allow_nan=False)

    def test_refit_uses_edited_training_center_for_intercept_without_rescaling(self):
        shifted_train = np.repeat((self.train + [13., -5.])[:, None, :], 3, axis=1)
        shifted_heldout = np.repeat((self.heldout + [13., -5.])[:, None, :], 3, axis=1)
        result = self.assess(edited_train_latents=shifted_train, edited_heldout_latents=shifted_heldout)
        for frozen, refitted in zip(result["arms"], result["refitted"]["arms"], strict=True):
            self.assertLess(frozen["targets"][0]["r2"], 0.)
            self.assertAlmostEqual(refitted["targets"][0]["r2"], 1.)
        self.assertEqual(result["fit"]["normalization"]["mean"], [0., 7.])
        np.testing.assert_allclose(result["fit"]["normalization"]["scale"], [np.sqrt(2.5), 1.])

    def test_refit_does_not_magnify_machine_precision_erasure_residual(self):
        tiny_train, tiny_heldout = self.train.copy(), self.heldout.copy()
        tiny_train[:, 0] *= 1e-14
        tiny_heldout[:, 0] *= 1e-14
        result = self.assess(edited_train_latents=tiny_train[:, None, :],
                             edited_heldout_latents=tiny_heldout[:, None, :], arm_names=["primary"])
        primary = result["refitted"]["arms"][0]
        self.assertEqual(primary["effective_rank"], 0)
        self.assertEqual(primary["targets"][0]["r2"], 0.)
        self.assertEqual(primary["targets"][0]["retention_ratio"], 0.)
        self.assertGreater(result["refitted"]["singular_value_cutoff"], 1e-12)

    def test_refit_fits_one_probe_per_arm_and_never_fits_heldout_features_or_labels(self):
        edited_train = np.repeat(self.train[:, None, :], 3, axis=1)
        fits = []
        original = retention._ridge_weights

        def capture_fit(*args):
            result = original(*args)
            fits.append(result[0].copy())
            return result

        with patch.object(retention, "_ridge_weights", side_effect=capture_fit):
            baseline = self.assess(edited_train_latents=edited_train)
            changed = self.assess(edited_train_latents=edited_train,
                                  heldout_latents=self.heldout + 50.,
                                  heldout_targets=self.heldout_targets * -3.,
                                  edited_heldout_latents=self.edited + 27.)
        self.assertEqual(len(fits), 8)
        for original_fit, changed_fit in zip(fits[:4], fits[4:], strict=True):
            np.testing.assert_array_equal(original_fit, changed_fit)
        self.assertEqual(baseline["fit"], changed["fit"])
        self.assertEqual(baseline["refitted"]["readout_count"], 3)
        self.assertNotEqual(baseline["refitted"]["arms"], changed["refitted"]["arms"])

    def test_observed_training_changes_refits_without_changing_frozen_readout(self):
        positive = np.repeat(self.train[:, None, :], 3, axis=1)
        negative = positive.copy()
        negative[:, :, 0] *= -1
        before = self.assess(edited_train_latents=positive)
        after = self.assess(edited_train_latents=negative)
        self.assertEqual(before["baseline"], after["baseline"])
        self.assertEqual(before["arms"], after["arms"])
        self.assertEqual(before["fit"], after["fit"])
        self.assertAlmostEqual(before["refitted"]["arms"][0]["targets"][0]["r2"], 1.)
        self.assertAlmostEqual(after["refitted"]["arms"][0]["targets"][0]["r2"], -3.)
        np.testing.assert_array_equal(positive[:, 0], self.train)
        np.testing.assert_array_equal(negative[:, 0, 0], -self.train[:, 0])

    def test_refitted_ratios_preserve_unavailable_baselines(self):
        edited_train = np.repeat(self.train[:, None, :], 3, axis=1)
        for heldout_targets, reason in [(np.full((3, 1), 3.), "baseline_r2_unavailable"),
                                       (6. - self.heldout_targets, "nonpositive_or_nonfinite_baseline_r2")]:
            with self.subTest(reason=reason):
                result = self.assess(edited_train_latents=edited_train, heldout_targets=heldout_targets)
                for arm in result["refitted"]["arms"]:
                    self.assertIsNone(arm["targets"][0]["retention_ratio"])
                    self.assertEqual(arm["targets"][0]["retention_ratio_unavailable_reason"], reason)

    def test_refit_requires_matching_numeric_training_row_and_arm_dimensions(self):
        training = np.repeat(self.train[:, None, :], 3, axis=1)
        for invalid in (training[:3], training[:, :2], training[:, :, :1], training[:, 0],
                        training.astype(bool), training + np.nan):
            with self.subTest(shape=invalid.shape, dtype=invalid.dtype), self.assertRaises(retention.RetentionError):
                self.assess(edited_train_latents=invalid)

    def test_edited_training_copy_and_decompositions_count_toward_admission(self):
        baseline = self.assess()
        self.assertIsNone(baseline["refitted"])
        training = np.repeat(self.train[:, None, :], 3, axis=1)
        for setting, limit in [("MAX_INPUT_BYTES", baseline["settings"]["input_float64_bytes"]),
                               ("MAX_DENSE_WORK", baseline["settings"]["estimated_dense_work"])]:
            with self.subTest(setting=setting), patch.object(retention, setting, limit):
                self.assess()
                with patch.object(retention, "_finite_copy") as copies, patch.object(retention, "_svd") as svd:
                    with self.assertRaises(retention.RetentionError):
                        self.assess(edited_train_latents=training)
                    copies.assert_not_called()
                    svd.assert_not_called()

    def test_refitting_checks_cancellation_between_decompositions(self):
        class Cancelled(RuntimeError):
            pass
        training = np.repeat(self.train[:, None, :], 3, axis=1)
        with patch.object(retention, "_svd", wraps=retention._svd) as svd:
            def cancel():
                if svd.call_count == 2:
                    raise Cancelled("stop after edited training decomposition")
            with self.assertRaises(Cancelled):
                self.assess(edited_train_latents=training, checkpoint=cancel)
            self.assertEqual(svd.call_count, 2)


if __name__ == "__main__":
    unittest.main()

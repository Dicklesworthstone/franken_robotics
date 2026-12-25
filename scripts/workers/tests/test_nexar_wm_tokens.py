"""Token-position residuals, actual edited features and bounded sampling."""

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
    import nexar_wm_reprobe as reprobe
    import nexar_wm_tokens as tokens
except ImportError:
    np = reprobe = tokens = None


@unittest.skipUnless(np is not None, "optional NumPy is required")
class TokenErasureTests(unittest.TestCase):
    def setUp(self):
        self.train_y = np.array([-3., -1., 1., 3.])
        self.heldout_y = np.array([-4., -2., 2., 4.])
        self.training = self.token_signal(self.train_y)
        self.heldout = self.token_signal(self.heldout_y)
        self.options = {
            "u": [[1.], [0.]], "v": [[1.], [0.]], "anchor": [0., 0.], "scale": [1., 1.],
            "train_groups": ["a", "b", "c", "d"], "heldout_groups": ["w", "x", "y", "z"],
            "ridge_alpha": 0., "rank_rtol": 1e-10, "sample_size": 2, "seed": 42,
            # All four groups move, and the shuffled training labels are
            # orthogonal to y: (-1, 3, -3, 1) dot (-3, -1, 1, 3) == 0.
            "shuffle_group_permutation": {"a": "b", "b": "d", "c": "a", "d": "c"},
        }

    @staticmethod
    def token_signal(y):
        return np.stack((np.column_stack((y, y)), np.column_stack((y, -y))), axis=1)

    def assess(self, **changes):
        options = dict(train_tokens=self.training, train_targets=self.train_y,
                       heldout_tokens=self.heldout, heldout_targets=self.heldout_y, **self.options)
        options.update(changes)
        return tokens.assess_token_erasure(**options)

    def test_cancelled_pooled_signal_survives_at_each_token(self):
        pooled = reprobe.assess_pooled_erasure(
            self.training.mean(axis=1), self.train_y, self.heldout.mean(axis=1), self.heldout_y,
            **{key: value for key, value in self.options.items() if key not in ("sample_size", "seed")},
        )
        self.assertEqual(pooled["checks"][0]["status"], "pass")
        self.assertAlmostEqual(pooled["erased"]["targets"][0]["r2"], 0., places=13)
        result = self.assess()
        self.assertEqual(result["status"], "token-level-residual")
        self.assertFalse(result["sampled_erasure_passed"])
        self.assertEqual(result["selection"]["positions"], [0, 1])
        self.assertEqual(result["checks"][0]["residual_positions"], [0, 1])
        for position in result["positions"]:
            self.assertEqual(position["status"], "token-level-residual")
            self.assertAlmostEqual(position["erased"]["targets"][0]["r2"], 1., places=13)
            self.assertAlmostEqual(position["null"]["targets"][0]["r2"], 0., places=13)
        self.assertFalse(result["token_level_erasure_verified"])
        json.dumps(result, allow_nan=False)

    def test_adjacent_labels_do_not_hide_signal_in_opposite_token_positions(self):
        signs = np.array([-1., -1., 1., 1.])
        x = self.token_signal(signs)
        y = np.where(signs < 0, 1., np.nextafter(1., 2.))
        result = self.assess(
            train_tokens=x, train_targets=y, heldout_tokens=x, heldout_targets=y,
            shuffle_group_permutation={"a": "b", "b": "c", "c": "d", "d": "a"},
        )
        self.assertEqual(result["status"], "token-level-residual")
        self.assertFalse(result["sampled_erasure_passed"])
        self.assertEqual(result["checks"][0]["residual_positions"], [0, 1])
        for position in result["positions"]:
            self.assertAlmostEqual(position["erased"]["targets"][0]["r2"], 1., places=13)
            self.assertAlmostEqual(position["null"]["targets"][0]["r2"], 0., places=13)

    def test_actual_edited_heldout_tokens_are_scored_without_changing_fits(self):
        fits = []
        original = reprobe._ridge_weights

        def record(*args):
            result = original(*args)
            fits.append(result[0].copy())
            return result

        with patch.object(reprobe, "_ridge_weights", record):
            analytic = self.assess()
            observed = self.assess(observed_heldout_tokens=np.zeros_like(self.heldout))
        self.assertEqual(len(fits), 12)
        for first, second in zip(fits[:6], fits[6:], strict=True):
            np.testing.assert_array_equal(first, second)
        self.assertEqual(analytic["status"], "token-level-residual")
        self.assertEqual(observed["status"], "sampled-pass")
        self.assertEqual(observed["heldout_source"], "caller_supplied_edited_tokens")
        self.assertFalse(observed["edited_checkpoint_taps_verified"])
        for first, second in zip(analytic["positions"], observed["positions"], strict=True):
            self.assertEqual(first["baseline"], second["baseline"])
            self.assertEqual(first["null"], second["null"])
            self.assertAlmostEqual(second["erased"]["targets"][0]["r2"], 0., places=13)

    def test_missing_null_is_inconclusive_even_after_complete_erasure(self):
        result = self.assess(shuffle_group_permutation=None, u=np.eye(2), v=np.eye(2))
        self.assertEqual(result["status"], "inconclusive")
        self.assertIsNone(result["sampled_erasure_passed"])
        self.assertEqual(result["checks"][0]["inconclusive_positions"], [0, 1])
        for position in result["positions"]:
            self.assertEqual(position["checks"][0]["reason"], "no_group_permutation_supplied")

    def test_constant_heldout_target_is_inconclusive(self):
        result = self.assess(heldout_targets=np.ones(4))
        self.assertIsNone(result["sampled_erasure_passed"])
        self.assertEqual(result["status"], "inconclusive")
        self.assertEqual(result["positions"][0]["checks"][0]["reason"], "constant_heldout_target")

    def test_residual_prevents_pass_even_when_another_target_is_inconclusive(self):
        result = self.assess(
            train_targets=np.column_stack((self.train_y, np.zeros(4))),
            heldout_targets=np.column_stack((self.heldout_y, np.zeros(4))),
        )
        self.assertEqual(result["checks"][0]["status"], "token-level-residual")
        self.assertEqual(result["checks"][1]["status"], "inconclusive")
        self.assertEqual(result["status"], "token-level-residual")
        self.assertFalse(result["sampled_erasure_passed"])
        self.assertTrue(all(item["status"] == "token-level-residual" for item in result["positions"]))

    def test_sampled_pass_reports_only_sampled_scope(self):
        train = np.repeat(np.column_stack((self.train_y, np.zeros(4)))[:, None, :], 5, axis=1)
        heldout = np.repeat(np.column_stack((self.heldout_y, np.zeros(4)))[:, None, :], 5, axis=1)
        result = self.assess(train_tokens=train, heldout_tokens=heldout)
        self.assertEqual(result["status"], "sampled-pass")
        self.assertTrue(result["sampled_erasure_passed"])
        self.assertFalse(result["selection"]["all_positions_sampled"])
        self.assertEqual(result["selection"]["sampled_position_count"], 2)
        self.assertEqual(result["selection"]["total_positions"], 5)
        self.assertFalse(result["token_level_erasure_verified"])
        self.assertIn("no unsampled-token guarantee", result["scope"])
        self.assertNotIn("causal_verdict", result)

    def test_seeded_selection_is_unique_stable_and_independent_of_targets(self):
        train = np.repeat(self.training[:, :1, :], 100, axis=1)
        heldout = np.repeat(self.heldout[:, :1, :], 100, axis=1)
        first = self.assess(train_tokens=train, heldout_tokens=heldout, sample_size=8, seed=11)
        repeat = self.assess(train_tokens=train, heldout_tokens=heldout, sample_size=8, seed=11,
                             heldout_targets=self.heldout_y + 17)
        other = self.assess(train_tokens=train, heldout_tokens=heldout, sample_size=8, seed=12)
        positions = first["selection"]["positions"]
        self.assertEqual(positions, sorted(set(positions)))
        self.assertEqual(len(positions), 8)
        self.assertEqual(first["selection"], repeat["selection"])
        self.assertNotEqual(positions, other["selection"]["positions"])

    def test_multiple_token_axes_and_strided_inputs_preserve_positions(self):
        train = np.repeat(self.training[:, None, :, :], 3, axis=1)[:, ::2, :, :]
        heldout = np.repeat(self.heldout[:, None, :, :], 3, axis=1)[:, ::2, :, :]
        result = self.assess(train_tokens=train, heldout_tokens=heldout, sample_size=64)
        self.assertEqual(result["selection"]["token_shape"], [2, 2])
        self.assertEqual(result["selection"]["positions"], [0, 1, 2, 3])
        self.assertEqual(result["selection"]["coordinates"], [[0, 0], [0, 1], [1, 0], [1, 1]])
        self.assertTrue(result["selection"]["all_positions_sampled"])
        self.assertEqual(result["checks"][0]["residual_positions"], [0, 1, 2, 3])

    def test_feature_vector_counts_as_one_token(self):
        result = self.assess(train_tokens=self.training[:, 0, :], heldout_tokens=self.heldout[:, 0, :])
        self.assertEqual(result["selection"]["positions"], [0])
        self.assertEqual(result["selection"]["coordinates"], [[]])
        self.assertEqual(result["selection"]["token_shape"], [])
        self.assertEqual(result["status"], "token-level-residual")

    def test_observed_shape_finiteness_and_invalid_configuration_refuse(self):
        bad_observed = self.heldout.copy()
        bad_observed[0, 0, 0] = np.nan
        cases = [
            {"observed_heldout_tokens": self.heldout[:1]}, {"observed_heldout_tokens": bad_observed},
            {"sample_size": 0}, {"sample_size": True}, {"sample_size": 65},
            {"seed": -1}, {"seed": True}, {"seed": 2**64}, {"checkpoint": False},
            {"train_tokens": np.ones((4, 0, 2))}, {"train_tokens": np.ones((4, 2, 2), dtype=bool)},
            {"train_tokens": np.ones((4, 3, 2))}, {"train_targets": [1., 2.]},
            {"heldout_targets": np.ones((4, 2))}, {"rank_rtol": 0.}, {"ridge_alpha": -1.},
        ]
        for case in cases:
            with self.subTest(case=list(case)):
                with self.assertRaises(tokens.TokenReprobeError):
                    self.assess(**case)

    def test_combined_bytes_and_svd_work_refuse_before_decomposition(self):
        with patch.object(np.linalg, "svd") as svd:
            with patch.object(tokens, "MAX_TOKEN_BYTES", 192):
                with self.assertRaisesRegex(tokens.TokenReprobeError, "combined"):
                    self.assess()
            with patch.object(tokens, "MAX_SVD_WORK", 1):
                with self.assertRaisesRegex(tokens.TokenReprobeError, "work bound"):
                    self.assess()
            with self.assertRaisesRegex(tokens.TokenReprobeError, "overlap"):
                self.assess(heldout_groups=["a"] * 4)
            svd.assert_not_called()

    def test_deadline_callback_stops_and_inputs_remain_unchanged(self):
        calls = []
        before = self.training.copy()
        options = copy.deepcopy(self.options)

        def checkpoint():
            calls.append(None)
            if len(calls) == 12:
                raise TimeoutError("planted token deadline")

        with self.assertRaisesRegex(TimeoutError, "planted token deadline"):
            self.assess(checkpoint=checkpoint)
        self.assertEqual(len(calls), 12)
        np.testing.assert_array_equal(self.training, before)
        self.assertEqual(self.options, options)


if __name__ == "__main__":
    unittest.main()

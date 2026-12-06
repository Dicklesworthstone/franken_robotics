"""Semantic activation checks with explicit in-memory bundle protocol doubles.

These tests isolate retained-array validation; they do not attest a live model
or replace the file-authentication and checkpoint integration suites.
"""

import copy
import hashlib
from pathlib import Path
import sys
from types import SimpleNamespace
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
    import nexar_wm_activation as activation
    from nexar_wm_interventions import _edit_digest


class ArrayBundle:
    """Small protocol double; file/digest authentication belongs to _Bundle."""

    def __init__(self):
        self.arrays, self.inventory, self.document = {}, {}, {}

    def put(self, name, value):
        array = np.asarray(value, dtype=np.float64)
        self.arrays[name] = array.copy()
        item = {"name": name, "bytes": array.nbytes,
                "blake3": hashlib.sha256(array.tobytes()).hexdigest()}
        self.inventory[name] = item
        return copy.deepcopy(item)

    def reference(self, descriptor):
        item = self.inventory[descriptor["name"]]
        if any(descriptor.get(key) != item[key] for key in item):
            raise activation.ActivationError("protocol double descriptor mismatch")
        return item

    def array(self, descriptor):
        return self.arrays[self.reference(descriptor)["name"]]


@unittest.skipUnless(np is not None, "optional NumPy is required")
class ActivationTests(unittest.TestCase):
    def setUp(self):
        self.make_fixture()

    def make_fixture(self, alpha=1., first=None, second=None, capture_rows=(4, 2, 3)):
        self.alpha = alpha
        self.selection = {"output_path": [], "invocation": 0}
        raw = np.asarray([
            [[-2., -1.], [-2., 1.]], [[2., -1.], [2., 1.]],
            [[3., 1.], [3., 3.]], [[4., 2.], [4., 4.]],
            [[5., 3.], [5., 5.]], [[6., 4.], [6., 6.]],
        ])
        self.capture = ArrayBundle()
        latents = raw.mean(axis=1)
        self.capture.document.update(
            latents=self.capture.put("latents.npy", latents),
            targets=self.capture.put("targets.npy", latents[:, :1]),
            pooling={"method": "mean", "feature_axis": -1, "reduced_axes": [0],
                     "source_shape": [2, 2], "source_dtype": "<f8", "output_dtype": "<f8",
                     "one_row_per_window": True},
        )
        self.rows = []
        for index, value in enumerate(raw):
            descriptor = self.capture.put(f"worker/capture_{index}.hidden.npy", value)
            self.rows.append({"job_id": f"capture_{index}", "tap": {
                **descriptor, "shape": [2, 2], "dtype": "<f8"}, "heads": {}})
        first = np.asarray([[1.], [0.]]) if first is None else np.asarray(first)
        second = np.asarray([[1.], [0.]]) if second is None else np.asarray(second)
        fit_arrays = {"u.npy": first, "v.npy": second, "anchor.npy": np.zeros(2),
                      "random_u.npy": np.asarray([[0.], [1.]]),
                      "random_v.npy": np.asarray([[0.], [1.]])}
        self.fitted = SimpleNamespace(
            root=Path("/fit"), primary={"u": {"name": "u.npy"}, "v": {"name": "v.npy"}},
            anchor={"name": "anchor.npy"}, tap="hidden", selection=copy.deepcopy(self.selection),
            controls=[{"name": "random-0000", "u": Path("/fit/random_u.npy"), "v": Path("/fit/random_v.npy")}],
            split={"train_rows": [0, 1], "heldout_rows": [2, 3, 4, 5],
                   "row_groups": ["train-a", "train-b", "held-a", "held-b", "held-c", "held-d"]},
            array=lambda path: fit_arrays[Path(path).name],
        )
        self.run = ArrayBundle()
        self.run.document["configuration"] = {"self_anchor_atol": 0., "self_anchor_rtol": 0.}
        factors = {name: self.run.put(name, value) for name, value in fit_arrays.items()}
        self.zero = self.run.put("zero_u.npy", np.zeros_like(first))
        self.cases, self.selected, self.observations = [], [], []
        for case_index, capture_row in enumerate(capture_rows):
            prefix = f"case{case_index}"
            baseline = raw[capture_row]
            base_response = self.response(prefix + "_base", baseline, job="infer")
            inputs = {role: factors[role + ".npy"] for role in ("u", "v", "anchor")}
            random_inputs = {role: factors["random_" + role + ".npy"] for role in ("u", "v")}
            case = {"inputs": inputs, "baseline": base_response, "control_arms": []}
            observations = []
            for arm_index, (arm_inputs, u, v) in enumerate([
                (inputs, first, second), (random_inputs, fit_arrays["random_u.npy"], fit_arrays["random_v.npy"]),
            ]):
                full_inputs = {**arm_inputs, "anchor": inputs["anchor"]}
                arm_prefix = prefix + f"a{arm_index}"
                controls = {
                    "zero_edit": {"bit_identical": True, "response": self.response(
                        arm_prefix + "_zero", baseline, inputs={**full_inputs, "u": self.zero}, alpha=1.)},
                    "self_anchor": {"allclose": True, "atol": 0., "rtol": 0., "response": self.response(
                        arm_prefix + "_self", baseline, inputs={**full_inputs, "anchor": base_response["outputs"][0]}, alpha=1.)},
                }
                # Independent two-stage implementation follows the actual worker.
                projected = (baseline - fit_arrays["anchor.npy"]) @ v
                updated = baseline - alpha * (projected @ u.T)
                observation = {"alpha": alpha, "response": self.response(
                    arm_prefix + "_edit", updated, inputs=full_inputs, alpha=alpha)}
                if arm_index == 0:
                    case["controls"] = controls
                else:
                    case["control_arms"].append({"inputs": arm_inputs, "controls": controls})
                observations.append(observation)
            self.cases.append(case)
            self.selected.append({"name": prefix, "capture_row": capture_row,
                                  "group_id": self.fitted.split["row_groups"][capture_row]})
            self.observations.append((observations[0], observations[1:]))

    def response(self, name, value, *, job="infer-edit", inputs=None, alpha=None):
        output = self.run.put(name + ".hidden.npy", value)
        response = {"schema": "frob.wm.ipc/1", "status": "ok", "job": job,
                    "job_id": name, "initialization": {"mode": "pretrained"},
                    "outputs": [output], "heads": {}}
        if inputs is not None:
            response["edit"] = {"tap": "hidden", "alpha": alpha,
                                "blake3": _edit_digest({"tap": "hidden", "alpha": alpha, "edit": inputs}, self.selection),
                                **self.selection}
        return response

    def collect(self, **kwargs):
        arguments = {"alpha": self.alpha, "atol": 0., "rtol": 0., **kwargs}
        return activation.collect_activation_data(self.capture, self.fitted, self.run,
            self.rows, self.cases, self.selected, self.observations, **arguments)

    def mutate_response_array(self, response, mutate):
        name = response["outputs"][0]["name"]
        self.run.arrays[name] = mutate(self.run.arrays[name].copy())

    def test_actual_arrays_have_deduplicated_probe_order_and_all_natural_rows(self):
        result = self.collect(include_tokens=True)
        self.assertEqual(result["heldout_capture_rows"], [2, 3, 4])
        np.testing.assert_array_equal(result["natural_heldout_pooled"], [[3, 2], [4, 3], [5, 4], [6, 5]])
        np.testing.assert_array_equal(result["observed_heldout_pooled"], [[0, 2], [0, 3], [0, 4]])
        np.testing.assert_array_equal(result["edited_pooled"][:, 0], [[0, 4], [0, 2], [0, 3]])
        np.testing.assert_array_equal(result["edited_pooled"][:, 1], [[5, 0], [3, 0], [4, 0]])
        self.assertEqual(result["train_tokens"].shape, (2, 2, 2))
        np.testing.assert_array_equal(result["heldout_tokens"].mean(axis=1), [[3, 2], [4, 3], [5, 4]])
        np.testing.assert_array_equal(result["train_targets"], [[-2], [2]])
        self.assertTrue(result["diagnostics"]["matched_control_taps_verified"])

    def test_pooled_mode_does_not_retain_token_arrays(self):
        result = self.collect()
        self.assertNotIn("train_tokens", result)
        self.assertNotIn("heldout_tokens", result)
        self.assertNotIn("observed_heldout_tokens", result)

    def test_explicit_training_partition_checks_actual_edits_without_heldout_labels(self):
        self.make_fixture(capture_rows=(1, 0))
        result = self.collect(split_role="train")
        self.assertEqual(result["selected_capture_rows"], [0, 1])
        np.testing.assert_array_equal(result["observed_selected_pooled"], [[0, 0], [0, 0]])
        np.testing.assert_array_equal(result["edited_pooled"][:, 1], [[2, 0], [-2, 0]])
        self.assertEqual(result["diagnostics"]["split_role"], "train")
        self.assertEqual(result["diagnostics"]["selected_capture_rows"], [0, 1])
        self.assertTrue(result["diagnostics"]["edited_checkpoint_taps_verified"])
        self.assertNotIn("heldout_capture_rows", result)
        self.assertNotIn("observed_heldout_pooled", result)
        self.assertNotIn("heldout_capture_rows", result["diagnostics"])
        self.assertNotIn("heldout_tokens", result)
        # Natural heldout calibration remains accurately named and unchanged.
        np.testing.assert_array_equal(result["natural_heldout_pooled"], [[3, 2], [4, 3], [5, 4], [6, 5]])

    def test_default_heldout_fields_remain_compatible_with_generic_selected_fields(self):
        result = self.collect(include_tokens=True)
        self.assertEqual(result["heldout_capture_rows"], result["selected_capture_rows"])
        self.assertIs(result["observed_heldout_pooled"], result["observed_selected_pooled"])
        self.assertEqual(result["diagnostics"]["split_role"], "heldout")
        self.assertEqual(result["diagnostics"]["heldout_capture_rows"], result["selected_capture_rows"])
        self.assertIn("observed_heldout_tokens", result)

    def test_training_campaign_cannot_enter_default_heldout_role(self):
        self.make_fixture(capture_rows=(1, 0))
        with self.assertRaisesRegex(activation.ActivationError, "fitted split"):
            self.collect()

    def test_requested_partition_rejects_wrong_role_and_mixed_rows(self):
        with self.assertRaisesRegex(activation.ActivationError, "fitted split"):
            self.collect(split_role="train")
        self.make_fixture(capture_rows=(0, 2))
        for role in ("train", "heldout"):
            with self.subTest(role=role), self.assertRaisesRegex(activation.ActivationError, "fitted split"):
                self.collect(split_role=role)
        for role in (None, True, "validation", ["train"]):
            with self.subTest(role=role), self.assertRaisesRegex(activation.ActivationError, "split_role"):
                self.collect(split_role=role)

    def test_training_partition_disallows_token_probes_and_wrong_group_identity(self):
        self.make_fixture(capture_rows=(0, 1))
        with self.assertRaisesRegex(activation.ActivationError, "do not support token"):
            self.collect(split_role="train", include_tokens=True)
        self.selected[0]["group_id"] = "held-a"
        with self.assertRaisesRegex(activation.ActivationError, "selected activation groups"):
            self.collect(split_role="train")

    def test_training_edit_parity_and_full_capture_pooling_are_rechecked(self):
        self.make_fixture(capture_rows=(0, 1))
        self.mutate_response_array(self.observations[0][0]["response"], lambda a: a + .25)
        with self.assertRaisesRegex(activation.ActivationError, "affine edit"):
            self.collect(split_role="train")
        self.make_fixture(capture_rows=(0, 1))
        self.capture.arrays[self.rows[5]["tap"]["name"]] += 1
        with self.assertRaisesRegex(activation.ActivationError, "pooled fitting"):
            self.collect(split_role="train")

    def test_wrong_primary_actual_tap_is_rejected_even_with_plausible_metadata(self):
        self.mutate_response_array(self.observations[0][0]["response"], lambda a: a + .25)
        with self.assertRaisesRegex(activation.ActivationError, "affine edit"):
            self.collect()

    def test_random_arm_actual_tap_is_checked(self):
        self.mutate_response_array(self.observations[0][1][0]["response"], lambda a: a + .25)
        with self.assertRaisesRegex(activation.ActivationError, "affine edit"):
            self.collect()

    def test_training_taps_must_reproduce_the_fitted_pooled_representation(self):
        self.capture.arrays[self.rows[0]["tap"]["name"]] += 1
        with self.assertRaisesRegex(activation.ActivationError, "pooled fitting"):
            self.collect()

    def test_natural_heldout_rows_outside_campaign_are_also_checked(self):
        self.capture.arrays[self.rows[5]["tap"]["name"]] += 1
        with self.assertRaisesRegex(activation.ActivationError, "pooled fitting"):
            self.collect()

    def test_baseline_must_match_raw_capture_even_when_its_mean_is_unchanged(self):
        def swap(a):
            return a[::-1].copy()
        self.mutate_response_array(self.cases[0]["baseline"], swap)
        with self.assertRaisesRegex(activation.ActivationError, "baseline tap"):
            self.collect()

    def test_zero_edit_is_bit_exact_including_signed_zero(self):
        name = self.cases[0]["controls"]["zero_edit"]["response"]["outputs"][0]["name"]
        self.run.arrays[name][0, 0] = -0.
        baseline_name = self.cases[0]["baseline"]["outputs"][0]["name"]
        self.run.arrays[baseline_name][0, 0] = 0.
        raw_name = self.rows[4]["tap"]["name"]
        self.capture.arrays[raw_name][0, 0] = 0.
        self.capture.arrays["latents.npy"][4] = self.capture.arrays[raw_name].mean(axis=0)
        with self.assertRaisesRegex(activation.ActivationError, "zero-edit activation"):
            self.collect()

    def test_self_anchor_must_reproduce_the_baseline(self):
        self.mutate_response_array(self.cases[0]["control_arms"][0]["controls"]["self_anchor"]["response"], lambda a: a + .1)
        with self.assertRaisesRegex(activation.ActivationError, "self-anchor activation"):
            self.collect()

    def test_receipts_bind_the_selected_invocation(self):
        self.observations[0][0]["response"]["edit"]["invocation"] = 1
        with self.assertRaisesRegex(activation.ActivationError, "receipt"):
            self.collect()

    def test_zero_receipt_cannot_claim_a_different_factor(self):
        self.cases[0]["controls"]["zero_edit"]["response"]["edit"]["blake3"] = "0" * 64
        with self.assertRaisesRegex(activation.ActivationError, "receipt"):
            self.collect()

    def test_requires_an_explicit_invocation_selector(self):
        self.fitted.selection.pop("invocation")
        with self.assertRaisesRegex(activation.ActivationError, "explicit tap invocation"):
            self.collect()

    def test_rejects_duplicate_response_outputs_and_head_aliases(self):
        response = self.observations[0][0]["response"]
        response["outputs"].append(copy.deepcopy(response["outputs"][0]))
        with self.assertRaisesRegex(activation.ActivationError, "duplicate output"):
            self.collect()
        response["outputs"].pop()
        response["heads"]["speed"] = {"output": response["outputs"][0]}
        with self.assertRaisesRegex(activation.ActivationError, "aliases"):
            self.collect()

    def test_rejects_bad_dtype_shape_and_nonfinite_activations(self):
        response = self.observations[0][0]["response"]
        name = response["outputs"][0]["name"]
        original = self.run.arrays[name]
        for value in (original.astype(np.float32), original.reshape(1, 4), original + np.nan):
            with self.subTest(shape=value.shape, dtype=value.dtype):
                self.run.arrays[name] = value
                with self.assertRaises(activation.ActivationError):
                    self.collect()
        self.run.arrays[name] = original

    def test_tolerances_are_explicit_bounded_numbers(self):
        for kwargs in ({"atol": None}, {"rtol": True}, {"atol": -1}, {"rtol": float("nan")}, {"atol": 1.01}):
            with self.subTest(kwargs=kwargs), self.assertRaises(activation.ActivationError):
                self.collect(**kwargs)

    def test_caller_tolerance_covers_native_precision_roundtrip(self):
        response = self.observations[0][0]["response"]
        self.mutate_response_array(response, lambda a: a + 1e-8)
        with self.assertRaises(activation.ActivationError):
            self.collect()
        result = self.collect(atol=1e-7)
        self.assertGreater(result["diagnostics"]["affine_max_absolute_error_by_arm"][0], 0.)
        self.assertLess(result["diagnostics"]["affine_max_absolute_error_by_arm"][0], 1e-7)

    def test_duplicate_cases_share_one_observed_probe_row_but_conflicts_refuse(self):
        self.cases.append(copy.deepcopy(self.cases[0]))
        self.selected.append(copy.deepcopy(self.selected[0]))
        self.observations.append(copy.deepcopy(self.observations[0]))
        result = self.collect()
        self.assertEqual(result["observed_heldout_pooled"].shape, (3, 2))
        self.assertEqual(result["edited_pooled"].shape, (4, 2, 2))
        old = self.observations[-1][0]["response"]
        edited = self.run.arrays[old["outputs"][0]["name"]] + 1e-8
        old["job_id"] = "repeated_different"
        old["outputs"] = [self.run.put("repeated_different.hidden.npy", edited)]
        with self.assertRaisesRegex(activation.ActivationError, "conflicting"):
            self.collect(atol=1e-6)

    def test_aggregate_token_memory_and_affine_work_are_bounded(self):
        with patch.object(activation, "MAX_ACTIVATION_BYTES", 200):
            with self.assertRaisesRegex(activation.ActivationError, "aggregate byte"):
                self.collect(include_tokens=True)
        with patch.object(activation, "MAX_AFFINE_WORK", 1):
            with self.assertRaisesRegex(activation.ActivationError, "operation bound"):
                self.collect()

    def test_fractional_dose_preserves_worker_matrix_multiplication_order(self):
        # Multiplication by .3 does not commute bit-for-bit with a matrix product.
        u = np.asarray([[.1], [.7]])
        v = np.asarray([[.3], [.9]])
        self.make_fixture(alpha=.3, first=u, second=v)
        baseline = self.run.arrays[self.cases[0]["baseline"]["outputs"][0]["name"]]
        worker_order = baseline - .3 * (((baseline - np.zeros(2)) @ v) @ u.T)
        early_scaling = baseline - (.3 * ((baseline - np.zeros(2)) @ v)) @ u.T
        self.assertFalse(np.array_equal(worker_order, early_scaling))
        result = self.collect()
        self.assertEqual(result["diagnostics"]["affine_max_absolute_error_by_arm"], [0., 0.])

    def test_cooperative_checkpoint_cancellation_is_not_swallowed(self):
        class Cancelled(RuntimeError):
            pass
        def cancel():
            raise Cancelled("cancel")
        with self.assertRaises(Cancelled):
            self.collect(checkpoint=cancel)


if __name__ == "__main__":
    unittest.main()

"""Readout binding against explicit file-format-aware bundle protocol doubles.

These tests isolate semantic binding and do not attest a real checkpoint.
Bundle byte authentication and real worker execution have separate suites.
"""

import copy
import io
import json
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
    import nexar_wm_readout as readout
    from nexar_wm_client import hash_bytes


class ArrayBundle:
    """In-memory bundle with real NPY/JSON bytes and truthful descriptors."""

    def __init__(self, root):
        self.root = Path(root)
        self.document, self.inventory, self.payloads = {}, {}, {}
        self.reads = []

    def put(self, name, payload):
        self.payloads[name] = payload
        item = {"name": name, "bytes": len(payload), "blake3": hash_bytes(payload)}
        self.inventory[name] = item
        return copy.deepcopy(item)

    def put_array(self, name, values):
        buffer = io.BytesIO()
        np.save(buffer, np.asarray(values, dtype=np.float64), allow_pickle=False)
        return self.put(name, buffer.getvalue())

    def reference(self, descriptor):
        item = self.inventory[descriptor["name"]]
        if any(key in descriptor and descriptor[key] != value for key, value in item.items()):
            raise readout.ReadoutError("protocol double descriptor mismatch")
        return item

    def read(self, descriptor):
        item = self.reference(descriptor)
        self.reads.append(item["name"])
        return self.payloads[item["name"]]

    def array(self, descriptor):
        return np.load(io.BytesIO(self.read(descriptor)), allow_pickle=False)


@unittest.skipUnless(np is not None, "optional NumPy is required")
class ReadoutBindingTests(unittest.TestCase):
    def setUp(self):
        self.original = ArrayBundle("/capture")
        self.readout = ArrayBundle("/readout")
        self.campaign = ArrayBundle("/campaign")
        groups = ["train-a", "train-a", "train-b", "train-b", "held-a", "held-b", "held-a", "held-c"]
        split = {"train_groups": ["train-a", "train-b"], "heldout_groups": ["held-a", "held-b", "held-c"],
                 "train_rows": [0, 1, 2, 3], "heldout_rows": [4, 5, 6, 7], "row_groups": groups}
        self.fitted = SimpleNamespace(tap="hidden", split=split, controls=[{"name": "random-0000"}])
        values = np.asarray([-2., -1., 1., 2., 3., 4., 5., 6.])
        self.raw = np.asarray([[[x, x*x], [x + 1, x*x + 2]] for x in values])
        self.targets = values[:, None]
        self.selection = {"output_path": [], "invocation": 0}
        description = {
            "taps": {"read": ["hidden", "downstream"], "write": ["hidden"],
                     "outputs": {"hidden": [], "downstream": []},
                     "invocations": {"hidden": 0, "downstream": 0}},
            "heads": [{"name": "speed", "kind": "speed", "output_shape": []}],
        }
        identities = {"worker_script_blake3": "a" * 64, "checkpoint_config_blake3": "b" * 64}
        self.rows, self.readout_rows = [], []
        for bundle, rows, tap in ((self.original, self.rows, "hidden"), (self.readout, self.readout_rows, "downstream")):
            for index, x in enumerate(values):
                frame = bundle.put_array(f"worker/frame_{index}.npy", [[x]])
                latent = bundle.put_array(f"worker/capture_{index}.{tap}.npy", self.raw[index])
                rows.append({"name": f"window-{index}", "row": index, "group_id": groups[index],
                             "job_id": f"capture_{index}", "initialization": {"mode": "pretrained"},
                             "frames": frame, "tap": {**latent, "shape": [2, 2], "dtype": "<f8"}, "heads": {}})
            bundle.document.update({
                "split": copy.deepcopy(split), "tap": tap, "tap_selection": copy.deepcopy(self.selection),
                "model_identity_attested": False, "group_provenance_attested": False,
                "declared_model_weight_id": "c" * 64, "settings": {"seed": "19", "device": "cpu"},
                "identities": copy.deepcopy(identities), "description": copy.deepcopy(description),
                "rows": rows, "latents": bundle.put_array("latents.npy", self.raw.mean(axis=1)),
                "targets": bundle.put_array("targets.npy", self.targets),
                "pooling": {"method": "mean", "feature_axis": -1, "reduced_axes": [0],
                            "source_shape": [2, 2], "source_dtype": "<f8", "output_dtype": "<f8",
                            "one_row_per_window": True},
            })
        self.write_manifest()
        self.campaign.document = {
            "configuration": {"tap": "hidden", "read_taps": ["hidden", "downstream"],
                              "seed": "19", "device": "cpu", "self_anchor_atol": 0., "self_anchor_rtol": 0.},
            "identities": copy.deepcopy(identities), "description": {"description": copy.deepcopy(description)},
        }
        self.cases, self.selected, self.observations = [], [], []
        for case_index, capture_row in enumerate([6, 4, 5, 6]):
            name, baseline = f"case-{case_index}", self.raw[capture_row]
            case = {"name": name, "group_id": groups[capture_row], "inputs": {
                        "frames": self.campaign.put_array(name + ".frames.npy", [[values[capture_row]]])},
                    "baseline": self.response(name + "-base", baseline, job="infer"), "control_arms": []}
            observations = []
            for arm_index in range(2):
                prefix = name + f"-arm-{arm_index}"
                controls = {
                    "zero_edit": {"bit_identical": True, "response": self.response(prefix + "-zero", baseline)},
                    "self_anchor": {"allclose": True, "atol": 0., "rtol": 0.,
                                    "response": self.response(prefix + "-anchor", baseline)},
                }
                observation = {"response": self.response(prefix + "-edit", baseline**2 * (arm_index + 1) + .125)}
                if arm_index == 0:
                    case["controls"] = controls
                else:
                    case["control_arms"].append({"name": "random-0000", "controls": controls})
                observations.append(observation)
            self.cases.append(case)
            self.selected.append({"name": name, "group_id": groups[capture_row], "capture_row": capture_row})
            self.observations.append((observations[0], observations[1:]))

    def write_manifest(self, **changes):
        document = self.readout.document
        manifest = {
            "schema": "frob.wm.intervention-fit-inputs/1", "tap": document["tap"],
            "tap_selection": document["tap_selection"], "model_weight_id": document["declared_model_weight_id"],
            "groups": document["split"]["row_groups"],
            "split": {"train": document["split"]["train_groups"], "heldout": document["split"]["heldout_groups"]},
            **{role: {"path": document[role]["name"], "blake3": document[role]["blake3"]}
               for role in ("latents", "targets")}, **changes,
        }
        document["fit_inputs"] = self.readout.put("fit-inputs.json", json.dumps(manifest).encode())

    def response(self, name, values, *, job="infer-edit"):
        output = self.campaign.put_array(name + ".downstream.npy", values)
        return {"schema": "frob.wm.ipc/1", "status": "ok", "job": job, "job_id": name,
                "initialization": {"mode": "pretrained"}, "outputs": [output], "heads": {}}

    def replace_response_array(self, response, values):
        response["outputs"][0] = self.campaign.put_array(response["outputs"][0]["name"], values)

    def collect(self, **changes):
        return readout.collect_readout_data(self.original, self.readout, self.fitted, self.campaign,
                                           self.rows, self.cases, self.selected, self.observations, **changes)

    def test_preserves_case_order_repetitions_and_actual_nonlinear_readouts(self):
        result = self.collect()
        indices = [6, 4, 5, 6]
        np.testing.assert_array_equal(result["train_latents"], self.raw[:4].mean(axis=1))
        np.testing.assert_array_equal(result["train_targets"], self.targets[:4])
        np.testing.assert_array_equal(result["heldout_latents"], self.raw[indices].mean(axis=1))
        np.testing.assert_array_equal(result["heldout_targets"], self.targets[indices])
        for arm_index in range(2):
            expected = (self.raw[indices]**2 * (arm_index + 1) + .125).mean(axis=1)
            np.testing.assert_array_equal(result["edited_heldout_latents"][:, arm_index], expected)
        self.assertEqual(result["heldout_groups"], ["held-a", "held-a", "held-b", "held-a"])
        self.assertEqual(result["diagnostics"]["heldout_capture_rows"], indices)
        self.assertFalse(result["diagnostics"]["downstream_order_attested"])
        self.assertFalse(result["diagnostics"]["model_identity_attested"])
        self.assertTrue(result["diagnostics"]["matched_control_taps_verified"])
        self.assertEqual(result["diagnostics"]["arm_names"], ["primary", "random-0000"])
        for index in range(8):
            self.assertIn(f"worker/frame_{index}.npy", self.original.reads)
            self.assertIn(f"worker/frame_{index}.npy", self.readout.reads)
            self.assertIn(f"worker/capture_{index}.downstream.npy", self.readout.reads)

    def test_training_partition_returns_selected_arrays_without_heldout_labels(self):
        self.campaign.document["configuration"]["split_role"] = "train"
        indices = [3, 0, 1, 2]
        for case, picked, (primary, controls), capture_row in zip(
                self.cases, self.selected, self.observations, indices, strict=True):
            group = self.fitted.split["row_groups"][capture_row]
            case["group_id"] = picked["group_id"] = group
            picked["capture_row"] = capture_row
            case["inputs"]["frames"] = self.campaign.put_array(
                case["inputs"]["frames"]["name"], [[self.targets[capture_row, 0]]],
            )
            raw = self.raw[capture_row]
            self.replace_response_array(case["baseline"], raw)
            for arm_index, (arm, observation) in enumerate(zip(
                    [case, *case["control_arms"]], [primary, *controls], strict=True)):
                for control in arm["controls"].values():
                    self.replace_response_array(control["response"], raw)
                self.replace_response_array(observation["response"], raw**2 * (arm_index + 1) + .125)
        result = self.collect(split_role="train")
        self.assertEqual(result["selected_capture_rows"], indices)
        self.assertEqual(result["diagnostics"]["split_role"], "train")
        np.testing.assert_array_equal(result["selected_targets"], self.targets[indices])
        np.testing.assert_array_equal(result["selected_latents"], self.raw[indices].mean(axis=1))
        for arm_index in range(2):
            expected = (self.raw[indices]**2 * (arm_index + 1) + .125).mean(axis=1)
            np.testing.assert_array_equal(result["edited_selected_latents"][:, arm_index], expected)
        self.assertFalse(any(key.startswith("heldout") or key == "edited_heldout_latents" for key in result))
        self.assertNotIn("heldout_capture_rows", result["diagnostics"])
        with self.assertRaisesRegex(readout.ReadoutError, "split role"):
            self.collect()
        self.selected[0]["capture_row"] = 4
        with self.assertRaisesRegex(readout.ReadoutError, "partition window"):
            self.collect(split_role="train")

    def test_partition_role_must_be_explicit_and_match_the_campaign(self):
        for role in ("train", "invalid", True, None):
            with self.subTest(role=role), self.assertRaises(readout.ReadoutError):
                self.collect(split_role=role)

    def test_wrong_training_frame_is_rejected_despite_truthful_descriptor(self):
        self.readout_rows[0]["frames"] = self.readout.put_array("worker/different.npy", [[123.]])
        with self.assertRaisesRegex(readout.ReadoutError, "frame identity"):
            self.collect()

    def test_wrong_targets_are_rejected_even_with_updated_manifest(self):
        self.readout.document["targets"] = self.readout.put_array("targets.npy", self.targets + 1)
        self.write_manifest()
        with self.assertRaisesRegex(readout.ReadoutError, "target identity"):
            self.collect()

    def test_readout_manifest_must_bind_the_exact_latent_and_target_files(self):
        self.write_manifest(latents={"path": "latents.npy", "blake3": "f" * 64})
        with self.assertRaisesRegex(readout.ReadoutError, "manifest array identity"):
            self.collect()

    def test_split_row_order_and_group_mismatches_are_rejected(self):
        self.readout_rows[0], self.readout_rows[1] = self.readout_rows[1], self.readout_rows[0]
        with self.assertRaisesRegex(readout.ReadoutError, "row order"):
            self.collect()
        self.setUp()
        self.readout.document["split"]["train_rows"] = [1, 0, 2, 3]
        with self.assertRaisesRegex(readout.ReadoutError, "split differs"):
            self.collect()

    def test_identity_seed_device_and_declaration_mismatches_are_rejected(self):
        mutations = [
            lambda: self.readout.document["identities"].update(worker_script_blake3="d" * 64),
            lambda: self.readout.document["identities"].update(checkpoint_config_blake3="d" * 64),
            lambda: self.readout.document["settings"].update(seed="20"),
            lambda: self.readout.document["settings"].update(device="cuda"),
            lambda: self.readout.document.update(declared_model_weight_id="d" * 64),
            lambda: self.readout.document.update(model_identity_attested=True),
        ]
        for mutate in mutations:
            self.setUp()
            mutate()
            with self.assertRaises(readout.ReadoutError):
                self.collect()

    def test_readout_must_differ_be_requested_and_have_an_explicit_matching_selector(self):
        self.readout.document["tap"] = "hidden"
        with self.assertRaisesRegex(readout.ReadoutError, "differ from the edit tap"):
            self.collect()
        self.setUp()
        self.campaign.document["configuration"]["read_taps"] = ["hidden"]
        with self.assertRaisesRegex(readout.ReadoutError, "not requested"):
            self.collect()
        self.setUp()
        self.campaign.document["description"]["description"]["taps"]["invocations"]["downstream"] = 1
        with self.assertRaisesRegex(readout.ReadoutError, "selectors"):
            self.collect()
        self.setUp()
        self.readout.document["tap_selection"].pop("invocation")
        self.readout.document["description"]["taps"]["invocations"].pop("downstream")
        self.campaign.document["description"]["description"]["taps"]["invocations"].pop("downstream")
        with self.assertRaisesRegex(readout.ReadoutError, "explicit invocation"):
            self.collect()

    def test_raw_training_and_unused_heldout_taps_must_reproduce_pooled_latents(self):
        for index in (0, 7):
            self.setUp()
            row = self.readout_rows[index]
            descriptor = self.readout.put_array(row["tap"]["name"], self.raw[index] + .25)
            row["tap"].update(descriptor)
            with self.assertRaisesRegex(readout.ReadoutError, "does not reproduce"):
                self.collect()

    def test_baseline_must_match_raw_capture_not_just_its_mean(self):
        response = self.cases[0]["baseline"]
        altered = self.raw[6].copy()
        altered[0, 0] += 1
        altered[1, 0] -= 1
        self.replace_response_array(response, altered)
        with self.assertRaisesRegex(readout.ReadoutError, "baseline differs"):
            self.collect()

    def test_missing_aliased_or_duplicate_readout_outputs_are_rejected(self):
        for defect in ("missing", "alias", "duplicate"):
            self.setUp()
            response = self.observations[0][0]["response"]
            if defect == "missing":
                response["outputs"] = []
            elif defect == "alias":
                response["heads"]["speed"] = {"output": response["outputs"][0]}
            else:
                response["outputs"].append(copy.deepcopy(response["outputs"][0]))
            with self.assertRaises(readout.ReadoutError):
                self.collect()

    def test_all_random_arm_control_taps_are_rechecked(self):
        for name in ("zero_edit", "self_anchor"):
            self.setUp()
            control = self.cases[0]["control_arms"][0]["controls"][name]
            self.replace_response_array(control["response"], self.raw[6] + .5)
            with self.assertRaisesRegex(readout.ReadoutError, "readout differs"):
                self.collect()

    def test_self_anchor_uses_the_recorded_bounded_tolerances(self):
        self.campaign.document["configuration"]["self_anchor_atol"] = .001
        for case in self.cases:
            for arm in [case, *case["control_arms"]]:
                arm["controls"]["self_anchor"]["atol"] = .001
        anchor = self.cases[0]["controls"]["self_anchor"]
        self.replace_response_array(anchor["response"], self.raw[6] + .0005)
        self.collect()
        anchor["atol"] = .1
        with self.assertRaisesRegex(readout.ReadoutError, "self-anchor"):
            self.collect()

    def test_nonfinite_and_wrong_shape_edited_readouts_are_rejected(self):
        for values in (np.full((2, 2), np.nan), np.zeros((1, 2))):
            self.setUp()
            self.replace_response_array(self.observations[0][0]["response"], values)
            with self.assertRaises(readout.ReadoutError):
                self.collect()

    def test_aggregate_numeric_bound_is_checked_before_loading_raw_taps(self):
        with patch.object(readout, "MAX_READOUT_BYTES", 500):
            with self.assertRaisesRegex(readout.ReadoutError, "aggregate numeric"):
                self.collect()
        self.assertNotIn("worker/capture_0.downstream.npy", self.readout.reads)

    def test_zero_control_campaign_omitting_control_arms_key_succeeds(self):
        self.fitted.controls = []
        for case in self.cases:
            case.pop("control_arms", None)
        self.observations = [(primary, []) for primary, _ in self.observations]
        result = self.collect()
        self.assertEqual(result["edited_selected_latents"].shape, (len(self.cases), 1, 2))

        # Negative control: non-list control_arms refuses cleanly with ReadoutError.
        self.cases[0]["control_arms"] = "bad"
        with self.assertRaisesRegex(readout.ReadoutError, "control arms must be a list"):
            self.collect()

    def test_cooperative_cancellation_is_propagated(self):
        class Cancelled(Exception):
            pass

        def cancel():
            raise Cancelled("stop")

        with self.assertRaises(Cancelled):
            self.collect(checkpoint=cancel)


if __name__ == "__main__":
    unittest.main()

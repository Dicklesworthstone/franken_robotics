"""Structured activation taps: bounded selectors and real CPU Torch interventions.

The small model and loader fixture are synthetic; its forward pass and hooks run
in Torch. These tests establish adapter behavior, not a released model's quality.
"""

from collections import namedtuple
from types import SimpleNamespace
import unittest

import test_nexar_wm_edits as fixture


WORKER = fixture.WORKER
np, torch = fixture.np, fixture.torch


class TapOutputSelectorTests(unittest.TestCase):
    def capabilities(self, outputs):
        return WORKER._tap_capabilities(
            {"taps": {"read": ["tap"], "write": ["tap"], "outputs": outputs}},
            {"tap": object()},
        )

    def test_selectors_are_optional_and_describe_copies_declared_paths(self):
        self.assertEqual(
            WORKER._tap_capabilities({}, {"": object(), "tap": object()}),
            {"read": ["tap"], "write": []},
        )
        path = ["hidden_states", 1, "latent"]
        capabilities = self.capabilities({"tap": path})
        self.assertEqual(capabilities["outputs"], {"tap": path})
        self.assertEqual(capabilities["write"], ["tap"])
        capabilities["outputs"]["tap"].append("changed")
        self.assertEqual(path, ["hidden_states", 1, "latent"])
        self.assertEqual(self.capabilities({"tap": []})["outputs"], {"tap": []})

    def test_invalid_configuration_is_bounded_and_rejected(self):
        invalid = [
            None, [], {"missing": []}, {True: []}, {"tap": "latent"},
            {"tap": [True]}, {"tap": [-1]}, {"tap": [1.0]},
            {"tap": [2**31 + 1]}, {"tap": [None]}, {"tap": [{}]},
            {"tap": [["latent"]]}, {"tap": ["x" * 129]},
            {"tap": [0] * (WORKER.MAX_TAP_OUTPUT_DEPTH + 1)},
            {f"tap-{index}": [] for index in range(257)},
        ]
        for outputs in invalid:
            with self.subTest(outputs=outputs):
                with self.assertRaises(WORKER.WorkerError) as caught:
                    self.capabilities(outputs)
                self.assertEqual(caught.exception.status, "invalid-configuration")
                self.assertLess(len(str(caught.exception)), 100)

    def test_selection_uses_literal_keys_and_copies_only_selected_ancestors(self):
        leaf, replacement, guard, auxiliary, metadata = [object() for _ in range(5)]
        output = {
            "state.with/slash": ([guard], {"": leaf, "metadata": metadata}),
            "auxiliary": auxiliary,
        }
        selected, parents = WORKER._select_tap_output(
            output, ["state.with/slash", 1, ""], writable=True,
        )
        self.assertIs(selected, leaf)
        updated = WORKER._replace_tap_output(parents, replacement)
        self.assertIsNot(updated, output)
        self.assertIs(type(updated), dict)
        self.assertIs(type(updated["state.with/slash"]), tuple)
        self.assertIsNot(updated["state.with/slash"], output["state.with/slash"])
        self.assertIsNot(updated["state.with/slash"][1], output["state.with/slash"][1])
        self.assertIs(updated["state.with/slash"][0], output["state.with/slash"][0])
        self.assertIs(updated["state.with/slash"][1]["metadata"], metadata)
        self.assertIs(updated["auxiliary"], auxiliary)
        self.assertIs(updated["state.with/slash"][1][""], replacement)
        self.assertIs(output["state.with/slash"][1][""], leaf)

    def test_plain_lists_preserve_type_and_unselected_elements(self):
        leaf, other, replacement = object(), object(), object()
        original = [other, [leaf]]
        selected, parents = WORKER._select_tap_output(original, [1, 0], writable=True)
        updated = WORKER._replace_tap_output(parents, replacement)
        self.assertIs(selected, leaf)
        self.assertIs(type(updated), list)
        self.assertIs(type(updated[1]), list)
        self.assertIs(updated[0], other)
        self.assertIs(updated[1][0], replacement)
        self.assertIs(original[1][0], leaf)

    def test_wrong_container_and_missing_key_or_index_do_not_guess(self):
        for output, path in [({}, [0]), ([], ["latent"]), ({}, ["missing"]), ([], [0]), (object(), [0])]:
            with self.subTest(path=path):
                with self.assertRaises(WORKER.WorkerError) as caught:
                    WORKER._select_tap_output(output, path, writable=False)
                self.assertEqual(caught.exception.status, "worker-error")
        leaf = object()
        self.assertIs(WORKER._select_tap_output(leaf, [], writable=False)[0], leaf)
        self.assertIs(WORKER._select_tap_output([leaf], None, writable=False)[0], leaf)
        self.assertIs(WORKER._select_tap_output(leaf, None, writable=False)[0], leaf)

    def test_custom_sequence_reads_remain_supported_but_writes_are_not_coerced(self):
        Pair = namedtuple("Pair", "latent auxiliary")
        leaf = object()
        output = Pair(leaf, object())
        self.assertIs(WORKER._select_tap_output(output, [0], writable=False)[0], leaf)
        with self.assertRaises(WORKER.WorkerError):
            WORKER._select_tap_output(output, [0], writable=True)

    def test_edit_identity_binds_selector_and_preserves_legacy_identity(self):
        edit = {"tap": "tap", "alpha": 1.0, "blake3": "a" * 64}
        self.assertIs(WORKER._bind_activation_edit(edit, {}), edit)
        first = WORKER._bind_activation_edit(edit, self.capabilities({"tap": ["latent"]}))
        repeated = WORKER._bind_activation_edit(edit, self.capabilities({"tap": ["latent"]}))
        other = WORKER._bind_activation_edit(edit, self.capabilities({"tap": ["alternate"]}))
        direct = WORKER._bind_activation_edit(edit, self.capabilities({"tap": []}))
        self.assertEqual(first, repeated)
        self.assertEqual(first["output_path"], ["latent"])
        self.assertEqual(len({edit["blake3"], first["blake3"], other["blake3"], direct["blake3"]}), 4)
        self.assertNotIn("output_path", edit)


def structured_model():
    class Tap(torch.nn.Module):
        def __init__(self):
            super().__init__()
            self.kind = "nested"
            self.guard = ["untouched"]
            self.metadata = {"label": "preserved"}
            self.auxiliary = torch.tensor([7.0], dtype=torch.float64)

        def forward(self, value):
            if self.kind == "nested":
                output = {
                    "hidden_states": (self.guard, {"latent": value, "metadata": self.metadata}),
                    "auxiliary": self.auxiliary,
                }
            elif self.kind == "dict":
                output = {"latent": value, "alternate": value + 10.0, "metadata": self.metadata}
            elif self.kind == "list":
                output = [self.guard, ({"latent": value, "metadata": self.metadata}, self.auxiliary)]
            elif self.kind == "tuple":
                output = (self.guard, value, self.auxiliary)
            elif self.kind == "legacy":
                output = (value, self.guard)
            else:
                output = value
            self.original = output
            return output

    class Model(torch.nn.Module):
        def __init__(self):
            super().__init__()
            self.tap = Tap()
            self.downstream = torch.nn.Identity()
            self.declaration = {"taps": {
                "read": ["tap", "downstream"], "write": ["tap"],
                "outputs": {"tap": ["hidden_states", 1, "latent"]},
            }}
            self.config = SimpleNamespace(to_dict=lambda: self.declaration)

        def forward(self, frames):
            output = self.tap(frames)
            self.received = output
            if self.tap.kind == "nested":
                hidden = output["hidden_states"][1]["latent"]
            elif self.tap.kind == "dict":
                hidden = output["latent"]
            elif self.tap.kind == "list":
                hidden = output[1][0]["latent"]
            elif self.tap.kind == "tuple":
                hidden = output[1]
            elif self.tap.kind == "legacy":
                hidden = output[0]
            else:
                hidden = output
            result = self.downstream(hidden)
            return SimpleNamespace(
                speed_mps=result[..., 0].mean(), collision_risk=result[..., 1].mean() / 10.0,
            )

    return Model()


@unittest.skipUnless(torch is not None and np is not None, "optional CPU torch and NumPy are required")
class StructuredTorchTapTests(unittest.TestCase):
    stage = fixture.ActivationEditTests.stage
    stage_bytes = fixture.ActivationEditTests.stage_bytes
    job = fixture.ActivationEditTests.job
    activation = fixture.ActivationEditTests.activation
    assert_no_hooks = fixture.ActivationEditTests.assert_no_hooks

    def setUp(self):
        fixture.ActivationEditTests.setUp(self)
        # The loader fixture closes over self.model, so every forward operation
        # below executes this real Torch module with its declared structure.
        self.model = structured_model()

    def test_nested_read_selector_reaches_declared_tensor(self):
        result = self.session.handle(self.job("read", edited=False))
        np.testing.assert_array_equal(self.activation(result, "tap"), [[1.0, 0.0]])
        self.assertEqual(result["speed_mps"], 1.0)
        self.assertIs(self.model.received, self.model.tap.original)
        self.assertEqual(
            self.session.describe()["taps"]["outputs"], {"tap": ["hidden_states", 1, "latent"]},
        )
        self.assert_no_hooks()

    def test_nested_write_updates_heads_without_mutating_original_containers(self):
        result = self.session.handle(self.job("edit"))
        np.testing.assert_array_equal(self.activation(result, "tap"), [[3.0, 1.0]])
        np.testing.assert_array_equal(self.activation(result, "downstream"), [[3.0, 1.0]])
        self.assertEqual(result["speed_mps"], 3.0)
        self.assertEqual(result["collision_risk"], 0.1)
        original, received = self.model.tap.original, self.model.received
        self.assertIsNot(received, original)
        self.assertIs(type(received["hidden_states"]), tuple)
        self.assertIs(received["hidden_states"][0], original["hidden_states"][0])
        self.assertIs(received["hidden_states"][1]["metadata"], original["hidden_states"][1]["metadata"])
        self.assertIs(received["auxiliary"], original["auxiliary"])
        np.testing.assert_array_equal(original["hidden_states"][1]["latent"].numpy(), [[1.0, 0.0]])
        self.assertEqual(result["edit"]["output_path"], ["hidden_states", 1, "latent"])
        self.assert_no_hooks()

    def test_explicit_dict_list_tuple_and_direct_tensor_selection(self):
        for kind, path in [("dict", ["latent"]), ("list", [1, 0, "latent"]), ("tuple", [1]), ("tensor", [])]:
            with self.subTest(kind=kind):
                self.model.tap.kind = kind
                self.model.declaration["taps"]["outputs"] = {"tap": path}
                result = self.session.handle(self.job(kind))
                np.testing.assert_array_equal(self.activation(result, "tap"), [[3.0, 1.0]])
                self.assertIs(type(self.model.received), type(self.model.tap.original))
                self.assertEqual(result["speed_mps"], 3.0)
                self.assert_no_hooks()

    def test_zero_edits_preserve_output_identity_and_saved_bytes(self):
        baseline = self.session.handle(self.job("normal", edited=False))
        zero = self.session.handle(self.job("zero-dose", alpha=0.0))
        self.assertIs(self.model.received, self.model.tap.original)
        zero_u = self.stage("zero-u.npy", [[0.0], [0.0]])
        request = self.job("zero-factor")
        request["params"]["edit"]["u"] = zero_u
        zero_factor = self.session.handle(request)
        self.assertIs(self.model.received, self.model.tap.original)
        for result in (zero, zero_factor):
            self.assertEqual(result["speed_mps"], baseline["speed_mps"])
            self.assertEqual(result["collision_risk"], baseline["collision_risk"])
            self.assertEqual([entry["blake3"] for entry in result["outputs"]],
                             [entry["blake3"] for entry in baseline["outputs"]])

    def test_missing_invalid_and_non_tensor_paths_recover_in_the_same_session(self):
        self.model.tap.kind = "dict"
        for index, selector in enumerate((None, ["absent"], [0], ["metadata"], [True])):
            if selector is None:
                self.model.declaration["taps"].pop("outputs", None)
            else:
                self.model.declaration["taps"]["outputs"] = {"tap": selector}
            with self.subTest(selector=selector):
                with self.assertRaises(WORKER.WorkerError) as caught:
                    self.session.handle(self.job(f"rejected-{index}"))
                self.assertIn(caught.exception.status, ("worker-error", "invalid-configuration"))
                self.assertEqual(list(self.scratch.glob(f"rejected-{index}.*.npy")), [])
                self.assert_no_hooks()
        self.model.declaration["taps"]["outputs"] = {"tap": ["latent"]}
        recovered = self.session.handle(self.job("recovered"))
        self.assertEqual(recovered["speed_mps"], 3.0)

    def test_selector_changes_the_edit_receipt_and_actual_intervention_target(self):
        self.model.tap.kind = "dict"
        self.model.declaration["taps"]["outputs"] = {"tap": ["latent"]}
        latent = self.session.handle(self.job("latent"))
        self.model.declaration["taps"]["outputs"] = {"tap": ["alternate"]}
        alternate = self.session.handle(self.job("alternate"))
        self.assertNotEqual(latent["edit"]["blake3"], alternate["edit"]["blake3"])
        self.assertEqual(alternate["edit"]["output_path"], ["alternate"])
        self.assertEqual(latent["speed_mps"], 3.0)
        self.assertEqual(alternate["speed_mps"], 1.0)

    def test_omitted_selector_retains_legacy_sequence_and_edit_identity(self):
        self.model.tap.kind = "legacy"
        self.model.declaration["taps"].pop("outputs")
        request = self.job("legacy")
        expected = self.session._load_edit(request["params"])["blake3"]
        result = self.session.handle(request)
        self.assertEqual(result["edit"]["blake3"], expected)
        self.assertNotIn("output_path", result["edit"])
        self.assertEqual(result["speed_mps"], 3.0)


if __name__ == "__main__":
    unittest.main()

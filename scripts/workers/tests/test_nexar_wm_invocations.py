"""Explicit invocation selectors using real CPU PyTorch forward hooks.

These small local modules establish worker semantics, not findings about a
released checkpoint. Only the checkpoint factories are substituted.
"""

import copy
import importlib.util
import io
from pathlib import Path
import sys
import tempfile
import types
import unittest
from unittest.mock import patch

try:
    import numpy as np
    import torch
except ImportError:
    np = torch = None


ROOT = Path(__file__).resolve().parents[3]
SPEC = importlib.util.spec_from_file_location(
    "nexar_wm_invocation_worker_under_test",
    ROOT / "scripts/workers/nexar_wm_worker.py",
)
WORKER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(WORKER)


class SharedIncrement(torch.nn.Module if torch is not None else object):
    def __init__(self, *, structured=False):
        super().__init__()
        self.structured = structured
        self.metadata = object()

    def forward(self, value):
        activation = value + 1.0
        if self.structured:
            return {"state": (activation, self.metadata)}
        return activation


class RepeatedTapModel(torch.nn.Module if torch is not None else object):
    """A shared module runs twice; only the first coordinate is intervened on."""

    def __init__(self, *, invocation=None, structured=False, varying_shapes=False):
        super().__init__()
        self.shared = SharedIncrement(structured=structured)
        self.head_input = torch.nn.Identity()
        self.structured = structured
        self.varying_shapes = varying_shapes
        self.forward_calls = 0
        self.after_calls = []
        self.capabilities = {
            "read": ["shared", "head_input"], "write": ["shared"],
        }
        if invocation is not None:
            self.capabilities["invocations"] = {"shared": invocation}
        if structured:
            self.capabilities["outputs"] = {"shared": ["state", 0]}
        self.config = types.SimpleNamespace(to_dict=lambda: {
            "taps": copy.deepcopy(self.capabilities),
            "input": {"dtype": "<f8", "rank": 2, "shape": [1, 2]},
            "heads": [
                {"name": "speed_mps", "kind": "speed", "output_shape": [], "unit": "m/s"},
                {"name": "collision_risk", "kind": "collision-risk", "output_shape": [], "unit": "1"},
            ],
        })

    def unpack(self, value):
        if not self.structured:
            return value
        if value["state"][1] is not self.shared.metadata:
            raise AssertionError("tap reconstruction changed unrelated metadata")
        return value["state"][0]

    def forward(self, frames):
        self.forward_calls += 1
        self.after_calls = []
        first_input = frames[:, :1] if self.varying_shapes else frames
        first = self.unpack(self.shared(first_input))
        self.after_calls.append(first.detach().clone())
        second_input = torch.cat((first, frames[:, 1:]), dim=-1) if self.varying_shapes else first
        second = self.unpack(self.shared(second_input))
        self.after_calls.append(second.detach().clone())
        final = self.head_input(second)
        return types.SimpleNamespace(
            speed_mps=final[..., 0].mean(),
            collision_risk=final[..., 1].mean() / 10.0,
        )


@unittest.skipUnless(torch is not None and np is not None, "optional CPU torch and NumPy are required")
class InvocationSelectorTests(unittest.TestCase):
    def setUp(self):
        torch.set_num_threads(1)
        self.temp = tempfile.TemporaryDirectory(prefix="frob-wm-invocations-")
        self.addCleanup(self.temp.cleanup)
        self.scratch = Path(self.temp.name)
        self.model = RepeatedTapModel()
        transformers = types.ModuleType("transformers")
        transformers.AutoConfig = types.SimpleNamespace(
            from_pretrained=lambda *a, **k: self.model.config,
        )
        transformers.AutoModel = types.SimpleNamespace(
            from_pretrained=lambda *a, **k: self.model,
            from_config=lambda *a, **k: self.model,
        )
        factories = patch.dict(sys.modules, {"transformers": transformers})
        factories.start()
        self.addCleanup(factories.stop)
        self.session = WORKER.WorkerSession(
            "nexar-hf", "local-test-model", "cpu", 2, str(self.scratch),
        )
        self.addCleanup(self.session.close)
        self.frames = self.stage("frames.npy", [[1.0, 2.0]])
        # h - (h - 0) V U^T doubles only h[..., 0].
        self.u = self.stage("u.npy", [[-1.0], [0.0]])
        self.v = self.stage("v.npy", [[1.0], [0.0]])
        self.anchor = self.stage("anchor.npy", [0.0, 0.0])

    def stage(self, name, values):
        buffer = io.BytesIO()
        np.save(buffer, np.asarray(values, dtype="<f8"), allow_pickle=False)
        payload = buffer.getvalue()
        (self.scratch / name).write_bytes(payload)
        return {"name": name, "blake3": WORKER._blake3_module().hash_hex(payload)}

    def replace_model(self, **options):
        self.session.close()
        self.model = RepeatedTapModel(**options)

    def job(self, job_id, *, edited=True, tap_layers=None, **params):
        arguments = {
            "seed": 3, "init": "pretrained",
            "tap_layers": ["shared", "head_input"] if tap_layers is None else tap_layers,
        }
        if edited:
            arguments.update({
                "tap": "shared", "alpha": 1.0,
                "edit": {"u": self.u, "v": self.v, "anchor": self.anchor},
            })
        arguments.update(params)
        return {
            "schema": WORKER.SCHEMA,
            "job": "infer-edit" if edited else "infer",
            "job_id": job_id, "inputs": [self.frames], "params": arguments,
            "output_quota_bytes": 1024 * 1024,
        }

    def activation(self, response, layer="shared"):
        descriptor = next(
            item for item in response["outputs"]
            if item["name"].endswith("." + layer + ".npy")
        )
        return np.load(self.scratch / descriptor["name"], allow_pickle=False)

    def assert_no_hooks(self):
        self.assertFalse(self.model.shared._forward_hooks)
        self.assertFalse(self.model.head_input._forward_hooks)

    def test_selected_invocation_changes_only_that_call_and_its_downstream(self):
        cases = (
            (0, 5.0, [[4.0, 3.0]], [[4.0, 3.0]], [[5.0, 4.0]]),
            (1, 6.0, [[6.0, 4.0]], [[2.0, 3.0]], [[6.0, 4.0]]),
        )
        for index, speed, captured, first, final in cases:
            with self.subTest(invocation=index):
                self.replace_model(invocation=index)
                result = self.session.handle(self.job(f"selected-{index}"))
                self.assertEqual(result["speed_mps"], speed)
                self.assertEqual(result["collision_risk"], 0.4)
                np.testing.assert_array_equal(self.activation(result), captured)
                np.testing.assert_array_equal(self.activation(result, "head_input"), final)
                np.testing.assert_array_equal(self.model.after_calls[0].numpy(), first)
                np.testing.assert_array_equal(self.model.after_calls[1].numpy(), final)
                self.assert_no_hooks()

    def test_read_selector_captures_requested_call_without_changing_heads(self):
        for index, expected in ((0, [[2.0, 3.0]]), (1, [[3.0, 4.0]])):
            with self.subTest(invocation=index):
                self.replace_model(invocation=index)
                result = self.session.handle(self.job(f"read-{index}", edited=False))
                self.assertEqual(result["speed_mps"], 3.0)
                np.testing.assert_array_equal(self.activation(result), expected)
                self.assert_no_hooks()

    def test_one_shot_duplicate_taps_refuse_before_hooks_or_outputs(self):
        self.replace_model(invocation=1)
        out_dir = self.scratch / "one-shot"
        request = {"out_dir": str(out_dir), "tap_layers": ["shared", "shared"]}
        frames = np.asarray([[1.0, 2.0]], dtype="<f8")
        with self.assertRaisesRegex(WORKER.WorkerError, "duplicate requested tap"):
            WORKER.run_nexar_hf(
                request, "local-test-model", "cpu", model=self.model, frames=frames,
            )
        self.assertEqual(self.model.forward_calls, 0)
        self.assertFalse(list(out_dir.glob("*.npy")))
        self.assert_no_hooks()

        request["tap_layers"] = ["shared"]
        result = WORKER.run_nexar_hf(
            request, "local-test-model", "cpu", model=self.model, frames=frames,
        )
        self.assertEqual(result["speed_mps"], 3.0)
        np.testing.assert_array_equal(
            np.load(out_dir / "shared.npy", allow_pickle=False), [[3.0, 4.0]],
        )
        self.assert_no_hooks()

    def test_absent_selector_preserves_last_read_and_edit_every_call(self):
        plain = self.session.handle(self.job("legacy-read", edited=False))
        self.assertEqual(plain["speed_mps"], 3.0)
        np.testing.assert_array_equal(self.activation(plain), [[3.0, 4.0]])
        edited = self.session.handle(self.job("legacy-edit"))
        self.assertEqual(edited["speed_mps"], 10.0)
        np.testing.assert_array_equal(self.activation(edited), [[10.0, 4.0]])
        np.testing.assert_array_equal(self.model.after_calls[0].numpy(), [[4.0, 3.0]])
        self.assertNotIn("invocations", self.session.describe()["taps"])
        self.assert_no_hooks()

    def test_unselected_call_can_have_incompatible_edit_dimensions(self):
        self.replace_model(invocation=1, varying_shapes=True)
        result = self.session.handle(self.job("different-shapes"))
        self.assertEqual(result["speed_mps"], 6.0)
        self.assertEqual(result["collision_risk"], 0.3)
        np.testing.assert_array_equal(self.model.after_calls[0].numpy(), [[2.0]])
        np.testing.assert_array_equal(self.activation(result), [[6.0, 3.0]])
        self.assert_no_hooks()

    def test_selected_write_fires_without_reading_that_tap(self):
        self.replace_model(invocation=0)
        result = self.session.handle(self.job("write-only", tap_layers=["head_input"]))
        self.assertEqual(result["speed_mps"], 5.0)
        np.testing.assert_array_equal(self.activation(result, "head_input"), [[5.0, 4.0]])
        self.assertFalse(any(item["name"].endswith(".shared.npy") for item in result["outputs"]))
        self.assert_no_hooks()

    def test_unreached_invocation_refuses_read_and_write_then_recovers(self):
        self.replace_model(invocation=2)
        for job_id, edited, layers in (
            ("missing-read", False, ["shared"]),
            ("missing-write", True, ["head_input"]),
        ):
            with self.subTest(job_id=job_id):
                with self.assertRaises(WORKER.WorkerError):
                    self.session.handle(self.job(job_id, edited=edited, tap_layers=layers))
                self.assertFalse(list(self.scratch.glob(job_id + ".*")))
                self.assert_no_hooks()
        self.model.capabilities["invocations"]["shared"] = 0
        recovered = self.session.handle(self.job("recovered"))
        self.assertEqual(recovered["speed_mps"], 5.0)
        np.testing.assert_array_equal(self.activation(recovered), [[4.0, 3.0]])
        self.assert_no_hooks()

    def test_invocation_counters_reset_on_every_inference(self):
        self.replace_model(invocation=1)
        first = self.session.handle(self.job("repeat-1"))
        second = self.session.handle(self.job("repeat-2"))
        for result in (first, second):
            self.assertEqual(result["speed_mps"], 6.0)
            np.testing.assert_array_equal(self.activation(result), [[6.0, 4.0]])
        self.assertEqual(
            [item["blake3"] for item in first["outputs"]],
            [item["blake3"] for item in second["outputs"]],
        )
        self.assertEqual(first["edit"]["blake3"], second["edit"]["blake3"])
        self.assert_no_hooks()

    def test_description_and_edit_digest_bind_explicit_invocation(self):
        identities = []
        for index in (None, 0, 1):
            self.replace_model(invocation=index)
            description = self.session.describe()["taps"]
            if index is None:
                self.assertNotIn("invocations", description)
            else:
                self.assertEqual(description["invocations"], {"shared": index})
            result = self.session.handle(self.job(f"identity-{index}"))
            if index is None:
                self.assertNotIn("invocation", result["edit"])
            else:
                self.assertEqual(result["edit"]["invocation"], index)
            identities.append(result["edit"]["blake3"])
        self.assertEqual(len(set(identities)), 3)
        self.assert_no_hooks()

    def test_output_path_and_invocation_select_one_structured_activation(self):
        self.replace_model(invocation=0, structured=True)
        description = self.session.describe()["taps"]
        self.assertEqual(description["outputs"], {"shared": ["state", 0]})
        self.assertEqual(description["invocations"], {"shared": 0})
        result = self.session.handle(self.job("structured-selected"))
        self.assertEqual(result["speed_mps"], 5.0)
        np.testing.assert_array_equal(self.activation(result), [[4.0, 3.0]])
        self.assertEqual(result["edit"]["output_path"], ["state", 0])
        self.assertEqual(result["edit"]["invocation"], 0)
        self.assert_no_hooks()

    def test_invocation_configuration_refuses_noninteger_and_unknown_taps(self):
        bad_values = (True, False, -1, 0.0, 1.5, "0", None, [], {})
        invalid = [{"shared": value} for value in bad_values]
        invalid.extend((None, [], "shared", {"missing": 0}))
        for index, declaration in enumerate(invalid):
            with self.subTest(declaration=declaration):
                self.replace_model()
                self.model.capabilities["invocations"] = declaration
                with self.assertRaises(WORKER.WorkerError):
                    self.session.describe()
                before = self.model.forward_calls
                with self.assertRaises(WORKER.WorkerError):
                    self.session.handle(self.job(f"invalid-{index}"))
                self.assertEqual(self.model.forward_calls, before)
                self.assertFalse(list(self.scratch.glob(f"invalid-{index}.*")))
                self.assert_no_hooks()

    def test_zero_edit_at_explicit_invocation_keeps_output_bytes(self):
        self.replace_model(invocation=1, structured=True)
        baseline = self.session.handle(self.job("zero-base", edited=False))
        edited = self.session.handle(self.job("zero-dose", alpha=0.0))
        self.assertEqual(edited["speed_mps"], baseline["speed_mps"])
        self.assertEqual(edited["collision_risk"], baseline["collision_risk"])
        self.assertEqual(
            [item["blake3"] for item in edited["outputs"]],
            [item["blake3"] for item in baseline["outputs"]],
        )
        self.assert_no_hooks()


if __name__ == "__main__":
    unittest.main()

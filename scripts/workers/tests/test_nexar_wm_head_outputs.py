"""Checkpoint-declared selectors for nested prediction outputs.

The analytic CPU model is shared with the declared-head tests. Only checkpoint
factories are substituted; no released model or learned-physics claim is used.
"""

import io
from pathlib import Path
import sys
import tempfile
from types import ModuleType, SimpleNamespace
import unittest
from unittest.mock import patch

import test_nexar_wm_heads as fixture


WORKER = fixture.WORKER
np, torch = fixture.np, fixture.torch
PATHS = {
    "velocity": ["predictions", "", 0],
    "risk": ["predictions", "", 1, "risk.value"],
    "path": ["predictions", "", 1, "trajectory"],
}


class NestedHeads(fixture.TinyHeads):
    def __init__(self):
        super().__init__()
        self.configuration["heads"] = [
            {**row, "output_path": list(PATHS[row["name"]])}
            for row in self.configuration["heads"] if row["name"] in PATHS
        ]
        self.layout = "nested"

    def forward(self, frames):
        heads = super().forward(frames)
        if self.layout == "root":
            return heads["path"]
        if self.layout == "flat":
            return heads
        if self.layout == "attributes":
            return SimpleNamespace(**heads)
        nested = {
            "predictions": {
                "": (heads["velocity"], {
                    "risk.value": heads["risk"], "trajectory": heads["path"],
                }),
            },
            "metadata": "not a prediction",
        }
        return SimpleNamespace(**nested) if self.layout == "nested-attributes" else nested


class HeadOutputDeclarationTests(unittest.TestCase):
    def model(self, path):
        configuration = {"heads": [{
            "name": "prediction", "kind": "other", "output_shape": [],
            "output_path": path,
        }]}
        model = SimpleNamespace(config=SimpleNamespace(to_dict=lambda: configuration))
        return model, configuration

    def test_output_paths_accept_boundaries_and_are_copied(self):
        for path in ([], ["", 0], ["x" * 128, 2**31], ["field"] * 16):
            with self.subTest(path=path):
                model, configuration = self.model(list(path))
                declared = WORKER._declared_heads(model)
                self.assertEqual(declared[0]["output_path"], path)
                declared[0]["output_path"].append("changed")
                self.assertEqual(configuration["heads"][0]["output_path"], path)

    def test_output_paths_reject_invalid_types_indices_and_bounds(self):
        paths = (None, "prediction", {}, (), [True], [False], [-1], [0.0], [1.5],
                 [2**31 + 1], [None], [[]], [{}], ["x" * 129], ["field"] * 17)
        for path in paths:
            with self.subTest(path=path):
                model, _ = self.model(path)
                with self.assertRaises(WORKER.WorkerError) as failure:
                    WORKER._declared_heads(model)
                self.assertEqual(failure.exception.status, "invalid-configuration")


@unittest.skipUnless(torch is not None and np is not None, "optional CPU Torch and NumPy are required")
class NestedPredictionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        previous = torch.get_num_threads()
        torch.set_num_threads(1)
        cls.addClassCleanup(torch.set_num_threads, previous)

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="frob-wm-head-outputs-")
        self.addCleanup(self.temp.cleanup)
        self.scratch = Path(self.temp.name)
        self.model = NestedHeads()
        loaders = ModuleType("transformers")
        loaders.AutoConfig = SimpleNamespace(from_pretrained=lambda *a, **k: self.model.config)
        loaders.AutoModel = SimpleNamespace(
            from_pretrained=lambda *a, **k: self.model,
            from_config=lambda *a, **k: self.model,
        )
        factories = patch.dict(sys.modules, {"transformers": loaders})
        factories.start()
        self.addCleanup(factories.stop)
        self.session = WORKER.WorkerSession("nexar-hf", "tiny-local-model", "cpu", 2, str(self.scratch))
        self.addCleanup(self.session.close)
        self.frames = self.stage("frames.npy", [[1.0, 2.0]])

    def stage(self, name, values):
        buffer = io.BytesIO()
        np.save(buffer, np.asarray(values, dtype="<f8"), allow_pickle=False)
        payload = buffer.getvalue()
        (self.scratch / name).write_bytes(payload)
        return {"name": name, "blake3": WORKER._blake3_module().hash_hex(payload)}

    def infer(self, job_id, *, edit=None, taps=None):
        params = {"seed": 7, "init": "pretrained", "tap_layers": ["tap"] if taps is None else taps}
        if edit is not None:
            params.update(edit)
        return self.session.handle({
            "schema": WORKER.SCHEMA, "job": "infer-edit" if edit is not None else "infer",
            "job_id": job_id, "inputs": [self.frames], "params": params,
            "output_quota_bytes": 1024 * 1024,
        })

    def head(self, response, name):
        descriptor = response["heads"][name]["output"]
        self.assertEqual(descriptor["name"], f"{response['job_id']}.head.{name}.npy")
        self.assertEqual(response["outputs"].count(descriptor), 1)
        payload = (self.scratch / descriptor["name"]).read_bytes()
        self.assertEqual(descriptor["bytes"], len(payload))
        self.assertEqual(descriptor["blake3"], WORKER._blake3_module().hash_hex(payload))
        array = np.load(io.BytesIO(payload), allow_pickle=False)
        self.assertEqual(array.shape, tuple(response["heads"][name]["shape"]))
        return array

    def assert_no_hooks(self):
        for module in self.model.modules():
            self.assertFalse(module._forward_hooks)

    def assert_no_publication(self, job_id):
        self.assertFalse(list(self.scratch.glob(job_id + ".*")))
        self.assert_no_hooks()

    def test_nested_predictions_keep_logical_names_and_follow_activation_edits(self):
        description = self.session.describe()
        self.assertEqual({row["name"]: row["output_path"] for row in description["heads"]}, PATHS)
        self.assertEqual(self.model.forward_calls, 0)
        baseline = self.infer("nested")
        self.assertEqual(set(baseline["heads"]), set(PATHS))
        self.assertEqual(baseline["speed_mps"], 2.0)
        self.assertEqual(baseline["collision_risk"], 0.6)
        np.testing.assert_array_equal(self.head(baseline, "path"), [[2.0, 6.0], [3.0, 6.5], [4.0, 7.0]])
        self.assertEqual(float(self.head(baseline, "velocity")), 2.0)
        self.assertEqual(float(self.head(baseline, "risk")), 0.6)
        edited = self.infer("edited", edit={
            "tap": "tap", "alpha": 1.0,
            "edit": {
                "u": self.stage("u.npy", [[1.0], [0.5]]),
                "v": self.stage("v.npy", [[1.0], [0.0]]),
                "anchor": self.stage("anchor.npy", [3.0, 2.0]),
            },
        })
        self.assertEqual(edited["speed_mps"], 6.0)
        self.assertEqual(edited["collision_risk"], 0.9)
        np.testing.assert_array_equal(self.head(edited, "path"), [[6.0, 9.0], [7.0, 9.5], [8.0, 10.0]])
        self.assertEqual(float(self.head(edited, "velocity")), 6.0)
        self.assertEqual(float(self.head(edited, "risk")), 0.9)
        self.assert_no_hooks()

    def test_empty_path_selects_root_tensor_for_single_head(self):
        self.model.layout = "root"
        row = next(row for row in self.model.configuration["heads"] if row["name"] == "path")
        self.model.configuration["heads"] = [{**row, "output_path": []}]
        result = self.infer("root-tensor", taps=[])
        self.assertEqual(set(result["heads"]), {"path"})
        self.assertEqual(len(result["outputs"]), 1)
        self.assertNotIn("speed_mps", result)
        self.assertNotIn("collision_risk", result)
        np.testing.assert_array_equal(self.head(result, "path"), [[2.0, 6.0], [3.0, 6.5], [4.0, 7.0]])
        self.assert_no_hooks()

    def test_missing_wrong_or_nonfinite_selected_values_publish_nothing_and_recover(self):
        velocity = self.model.configuration["heads"][0]
        invalid_paths = (["absent"], ["predictions", "", 9], ["predictions", "", 1],
                         ["predictions", "", 1, "trajectory", 0], ["predictions", 0])
        for index, path in enumerate(invalid_paths):
            with self.subTest(path=path):
                velocity["output_path"] = path
                with self.assertRaises(WORKER.WorkerError):
                    self.infer(f"bad-path-{index}")
                self.assert_no_publication(f"bad-path-{index}")
        velocity["output_path"] = list(PATHS["velocity"])
        # Explicit paths never invoke arbitrary attributes, even though the
        # backwards-compatible direct-name path still accepts such outputs.
        self.model.layout = "nested-attributes"
        with self.assertRaises(WORKER.WorkerError):
            self.infer("no-attributes")
        self.assert_no_publication("no-attributes")
        self.model.layout = "nested"
        for index, value in enumerate((torch.tensor([2.0]), torch.tensor(2, dtype=torch.int64),
                                       torch.tensor(float("nan")))):
            self.model.override["velocity"] = value
            with self.subTest(value=value), self.assertRaises(WORKER.WorkerError):
                self.infer(f"bad-leaf-{index}")
            self.assert_no_publication(f"bad-leaf-{index}")
        self.model.override.clear()
        # A later head failure must not publish already prepared scalars/taps.
        self.model.override["path"] = torch.full((3, 2), float("inf"), dtype=torch.float64)
        with self.assertRaises(WORKER.WorkerError):
            self.infer("late-failure")
        self.assert_no_publication("late-failure")
        self.model.override.clear()
        self.assertEqual(self.infer("recovered")["speed_mps"], 2.0)
        self.assert_no_hooks()

    def test_invalid_configuration_refuses_before_forward_or_files(self):
        row = self.model.configuration["heads"][0]
        for index, path in enumerate(([True], [-1], "predictions", ["x"] * 17)):
            row["output_path"] = path
            with self.subTest(path=path):
                with self.assertRaises(WORKER.WorkerError):
                    self.session.describe()
                with self.assertRaises(WORKER.WorkerError):
                    self.infer(f"bad-config-{index}")
                self.assertEqual(self.model.forward_calls, 0)
                self.assert_no_publication(f"bad-config-{index}")

    def test_absent_path_preserves_mapping_attribute_and_scalar_alias_bytes(self):
        nested = self.infer("explicit-paths")
        for row in self.model.configuration["heads"]:
            row.pop("output_path")
        for layout in ("flat", "attributes"):
            self.model.layout = layout
            legacy = self.infer("legacy-" + layout)
            self.assertEqual(legacy["speed_mps"], nested["speed_mps"])
            self.assertEqual(legacy["collision_risk"], nested["collision_risk"])
            for name in PATHS:
                self.assertEqual(legacy["heads"][name]["output"]["blake3"],
                                 nested["heads"][name]["output"]["blake3"])
            self.assertTrue(all("output_path" not in row for row in self.session.describe()["heads"]))
            self.assert_no_hooks()

    def test_one_shot_adapter_resolves_nested_scalar_aliases_without_sidecars(self):
        destination = self.scratch / "one-shot"
        result = WORKER.run_nexar_hf({
            "frames_npy": str(self.scratch / self.frames["name"]),
            "out_dir": str(destination), "seed": 7, "tap_layers": ["tap"],
        }, "tiny-local-model", "cpu", model=self.model)
        self.assertEqual(result["speed_mps"], 2.0)
        self.assertEqual(result["collision_risk"], 0.6)
        self.assertNotIn("heads", result)
        self.assertEqual([path.name for path in destination.iterdir()], ["tap.npy"])
        np.testing.assert_array_equal(np.load(destination / "tap.npy", allow_pickle=False), [[1.0, 2.0]])
        self.assert_no_hooks()


if __name__ == "__main__":
    unittest.main()

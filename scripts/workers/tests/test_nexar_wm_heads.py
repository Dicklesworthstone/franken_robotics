"""Declared-head transport tests using a real small CPU Torch model.

Only local checkpoint loaders are substituted. The model produces analytic
scalar, path, and multimode trajectory predictions; these tests are not
validation of a released checkpoint or evidence of learned physical knowledge.
"""

import copy
import importlib.util
import io
from pathlib import Path
import sys
import tempfile
from types import ModuleType, SimpleNamespace
import unittest
from unittest.mock import patch

try:
    import numpy as np
    import torch
except ImportError:
    np = torch = None

ROOT = Path(__file__).resolve().parents[3]
SPEC = importlib.util.spec_from_file_location(
    "frob_head_worker_test", ROOT / "scripts/workers/nexar_wm_worker.py",
)
WORKER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(WORKER)


class TinyHeads(torch.nn.Module if torch is not None else object):
    def __init__(self):
        super().__init__()
        self.tap = torch.nn.Identity()
        self.project = torch.nn.Linear(2, 2, bias=False, dtype=torch.float64)
        with torch.no_grad():
            self.project.weight.copy_(torch.tensor([[2.0, 0.0], [0.0, 3.0]]))
        # These modules let collision tests request actual module names, rather
        # than accidentally testing the unrelated missing-module refusal.
        self.head = torch.nn.Module()
        self.head.add_module("velocity", torch.nn.Identity())
        self.head.add_module("Velocity", torch.nn.Identity())
        self.configuration = {
            "input": {"dtype": "<f8", "rank": 2},
            "taps": {"read": ["tap", "project"], "write": ["tap"]},
            "heads": [
                {"name": "velocity", "kind": "speed", "output_shape": [], "unit": "m/s"},
                {"name": "risk", "kind": "collision-risk", "output_shape": [], "unit": "1"},
                {"name": "path", "kind": "ego-path", "output_shape": [3, 2],
                 "unit": "m", "frame": "ego", "horizon_s": 1.0, "dt_s": 0.5},
                {"name": "modes", "kind": "trajectories", "output_shape": [2, 4, 2],
                 "unit": "m", "frame": "ego", "horizon_s": 1.5, "dt_s": 0.5},
            ],
        }
        self.config = SimpleNamespace(to_dict=lambda: copy.deepcopy(self.configuration))
        self.override = {}
        self.omit = set()
        self.attribute_outputs = False
        self.legacy_aliases = False
        self.forward_calls = 0

    def forward(self, frames):
        self.forward_calls += 1
        point = self.project(self.tap(frames)).mean(dim=0)
        path = torch.stack((
            point,
            point + point.new_tensor([1.0, 0.5]),
            point + point.new_tensor([2.0, 1.0]),
        ))
        steps = torch.arange(4, dtype=point.dtype, device=point.device)
        modes = torch.stack((
            torch.stack((point[0] + steps, point[1] + 2.0 * steps), dim=1),
            torch.stack((point[0] - steps, point[1] + 0.5 * steps), dim=1),
        ))
        heads = {"velocity": point[0], "risk": point[1] / 10.0, "path": path, "modes": modes}
        if self.legacy_aliases:
            heads.update(speed_mps=heads["velocity"], collision_risk=heads["risk"])
        heads.update(self.override)
        for name in self.omit:
            heads.pop(name, None)
        return SimpleNamespace(**heads) if self.attribute_outputs else heads


@unittest.skipUnless(torch is not None and np is not None, "optional CPU Torch and NumPy are required")
class DeclaredHeadTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        previous = torch.get_num_threads()
        torch.set_num_threads(1)
        cls.addClassCleanup(torch.set_num_threads, previous)

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="frob-wm-heads-")
        self.addCleanup(self.temp.cleanup)
        self.scratch = Path(self.temp.name)
        self.model = TinyHeads()
        loaders = ModuleType("transformers")
        loaders.AutoConfig = SimpleNamespace(from_pretrained=lambda *a, **k: self.model.config)
        loaders.AutoModel = SimpleNamespace(
            from_pretrained=lambda *a, **k: self.model,
            from_config=lambda *a, **k: self.model,
        )
        # Restore only the loader stub. Restoring all of sys.modules removes
        # lazy Torch imports but leaves their native registrations behind.
        if "transformers" in sys.modules:
            self.addCleanup(sys.modules.__setitem__, "transformers", sys.modules["transformers"])
        else:
            self.addCleanup(sys.modules.pop, "transformers", None)
        sys.modules["transformers"] = loaders
        self.session = WORKER.WorkerSession("nexar-hf", "tiny-local-model", "cpu", 2, str(self.scratch))
        self.addCleanup(self.session.close)
        self.frames = self.stage("frames.npy", [[1.0, 2.0]])

    def stage(self, name, values):
        buffer = io.BytesIO()
        np.save(buffer, np.asarray(values, dtype="<f8"), allow_pickle=False)
        payload = buffer.getvalue()
        (self.scratch / name).write_bytes(payload)
        return {"name": name, "blake3": WORKER._blake3_module().hash_hex(payload)}

    def request(self, job_id, *, taps=None, edit=None, quota=1024 * 1024):
        params = {"seed": 7, "init": "pretrained", "tap_layers": ["tap"] if taps is None else taps}
        if edit is not None:
            params.update(edit)
        return {
            "schema": WORKER.SCHEMA, "job": "infer-edit" if edit is not None else "infer",
            "job_id": job_id, "inputs": [self.frames], "params": params,
            "output_quota_bytes": quota,
        }

    def infer(self, job_id, **kwargs):
        return self.session.handle(self.request(job_id, **kwargs))

    def assert_no_hooks(self):
        for module in self.model.modules():
            self.assertFalse(module._forward_hooks)

    def assert_no_publication(self, job_id):
        self.assertFalse(list(self.scratch.glob(job_id + ".*")))
        self.assert_no_hooks()

    def head(self, response, name):
        record = response["heads"][name]
        output = record["output"]
        self.assertEqual(Path(output["name"]).name, output["name"])
        self.assertEqual(output["name"], response["job_id"] + ".head." + name + ".npy")
        self.assertEqual(response["outputs"].count(output), 1)
        payload = (self.scratch / output["name"]).read_bytes()
        self.assertEqual(output["bytes"], len(payload))
        self.assertEqual(output["blake3"], WORKER._blake3_module().hash_hex(payload))
        array = np.load(io.BytesIO(payload), allow_pickle=False)
        self.assertEqual(array.dtype, np.dtype("<f8"))
        self.assertEqual(array.shape, tuple(record["shape"]))
        self.assertTrue(np.isfinite(array).all())
        return array

    def declarations(self, *names):
        self.model.configuration["heads"] = [
            row for row in self.model.configuration["heads"] if row["name"] in names
        ]

    def test_scalar_path_and_arbitrary_mode_count_have_correct_bytes_shapes_and_hashes(self):
        description = self.session.describe()
        declared_shapes = {head["name"]: head["output_shape"] for head in description["heads"]}
        self.assertEqual(self.model.forward_calls, 0)
        result = self.infer("known-heads")
        self.assertEqual(result["status"], "ok")
        self.assertEqual(set(result["heads"]), {"velocity", "risk", "path", "modes"})
        self.assertEqual(len(result["outputs"]), 5)
        self.assertEqual(result["outputs"][0]["name"], "known-heads.tap.npy")
        self.assertEqual(result["heads"]["path"]["kind"], "ego-path")
        self.assertEqual(result["heads"]["modes"]["kind"], "trajectories")
        self.assertEqual({name: head["shape"] for name, head in result["heads"].items()}, declared_shapes)
        self.assertEqual(float(self.head(result, "velocity")), 2.0)
        self.assertEqual(float(self.head(result, "risk")), 0.6)
        np.testing.assert_array_equal(self.head(result, "path"), [[2.0, 6.0], [3.0, 6.5], [4.0, 7.0]])
        np.testing.assert_array_equal(self.head(result, "modes"), [
            [[2.0, 6.0], [3.0, 8.0], [4.0, 10.0], [5.0, 12.0]],
            [[2.0, 6.0], [1.0, 6.5], [0.0, 7.0], [-1.0, 7.5]],
        ])
        self.assertEqual(result["speed_mps"], 2.0)
        self.assertEqual(result["collision_risk"], 0.6)
        self.assert_no_hooks()

    def test_mapping_and_attribute_outputs_agree_and_undeclared_outputs_are_ignored(self):
        mapping = self.infer("mapping")
        self.model.attribute_outputs = True
        self.model.override["undeclared"] = torch.tensor(float("nan"))
        attributes = self.infer("attributes")
        self.assertEqual(set(attributes["heads"]), set(mapping["heads"]))
        for name in mapping["heads"]:
            np.testing.assert_array_equal(self.head(mapping, name), self.head(attributes, name))
        self.assertFalse(any("undeclared" in row["name"] for row in attributes["outputs"]))

    def test_trajectory_only_and_explicit_headless_models_do_not_fabricate_scalar_aliases(self):
        self.declarations("path", "modes")
        self.model.omit.update(("velocity", "risk"))
        trajectory = self.infer("trajectory-only")
        self.assertEqual(set(trajectory["heads"]), {"path", "modes"})
        self.assertNotIn("speed_mps", trajectory)
        self.assertNotIn("collision_risk", trajectory)
        self.assertEqual(self.head(trajectory, "modes").shape, (2, 4, 2))
        self.model.configuration["heads"] = []
        headless = self.infer("headless")
        self.assertEqual(headless["heads"], {})
        self.assertNotIn("speed_mps", headless)
        self.assertNotIn("collision_risk", headless)
        self.assertEqual([row["name"] for row in headless["outputs"]], ["headless.tap.npy"])

    def test_missing_declaration_key_preserves_legacy_scalar_adapter(self):
        self.model.configuration.pop("heads")
        self.model.legacy_aliases = True
        result = self.infer("legacy-config")
        self.assertNotIn("heads", result)
        self.assertEqual(result["speed_mps"], 2.0)
        self.assertEqual(result["collision_risk"], 0.6)
        self.assertEqual([row["name"] for row in result["outputs"]], ["legacy-config.tap.npy"])
        self.model.omit.add("collision_risk")
        with self.assertRaises(WORKER.WorkerError):
            self.infer("missing-legacy-head")
        self.assert_no_publication("missing-legacy-head")

    def test_explicit_headless_declaration_does_not_consume_undeclared_legacy_scalars(self):
        self.model.configuration["heads"] = []
        self.model.legacy_aliases = True
        result = self.infer("headless-with-extra-scalars", taps=[])
        self.assertEqual(result["heads"], {})
        self.assertEqual(result["outputs"], [])
        self.assertNotIn("speed_mps", result)
        self.assertNotIn("collision_risk", result)

    def test_scalar_aliases_require_exact_scalar_shape_and_compatible_units(self):
        self.declarations("velocity", "risk")
        self.model.configuration["heads"][0]["unit"] = "km/h"
        self.model.configuration["heads"][1]["unit"] = "%"
        wrong_units = self.infer("wrong-units", taps=[])
        self.assertNotIn("speed_mps", wrong_units)
        self.assertNotIn("collision_risk", wrong_units)
        self.assertEqual(float(self.head(wrong_units, "velocity")), 2.0)
        self.model.configuration["heads"][0].update(unit="m/s", output_shape=[1])
        self.model.override["velocity"] = torch.tensor([2.0], dtype=torch.float64)
        singleton = self.infer("singleton-speed", taps=[])
        self.assertEqual(self.head(singleton, "velocity").shape, (1,))
        self.assertNotIn("speed_mps", singleton)

    def test_ambiguous_scalar_kind_exports_every_head_without_an_arbitrary_alias(self):
        self.declarations("velocity")
        self.model.configuration["heads"].append(
            {"name": "alternate", "kind": "speed", "output_shape": [], "unit": "m/s"},
        )
        self.model.override["alternate"] = torch.tensor(9.0, dtype=torch.float64)
        result = self.infer("two-speeds", taps=[])
        self.assertNotIn("speed_mps", result)
        self.assertEqual(float(self.head(result, "velocity")), 2.0)
        self.assertEqual(float(self.head(result, "alternate")), 9.0)

    def test_missing_or_wrongly_shaped_declared_head_refuses_before_any_publication(self):
        self.model.omit.add("path")
        with self.assertRaises(WORKER.WorkerError):
            self.infer("missing-path")
        self.assert_no_publication("missing-path")
        self.model.omit.clear()
        for index, shape in enumerate(((1, 3, 2), (2, 3), (6,), ())):
            with self.subTest(shape=shape):
                self.model.override["path"] = torch.zeros(shape, dtype=torch.float64)
                with self.assertRaises(WORKER.WorkerError):
                    self.infer(f"wrong-shape-{index}")
                self.assert_no_publication(f"wrong-shape-{index}")
        self.model.override.clear()
        self.assertEqual(self.infer("shape-recovered")["status"], "ok")

    def test_nonfinite_and_nonfloating_heads_refuse_without_publishing_taps(self):
        invalid = (
            torch.full((3, 2), float("nan"), dtype=torch.float64),
            torch.full((3, 2), float("inf"), dtype=torch.float64),
            torch.full((3, 2), float("-inf"), dtype=torch.float64),
            torch.zeros((3, 2), dtype=torch.int64),
            torch.zeros((3, 2), dtype=torch.bool),
            torch.zeros((3, 2), dtype=torch.complex128),
            np.full((3, 2), "hidden-value", dtype=object),
            "hidden-value",
        )
        for index, value in enumerate(invalid):
            with self.subTest(index=index):
                self.model.override["path"] = value
                with self.assertRaises(WORKER.WorkerError) as caught:
                    self.infer(f"bad-values-{index}")
                self.assertNotIn("hidden-value", str(caught.exception))
                self.assert_no_publication(f"bad-values-{index}")
        self.model.override.clear()
        self.assertEqual(self.infer("finite-recovered")["status"], "ok")

    def test_scalar_only_inference_requires_unambiguous_declared_speed_and_risk(self):
        speed, risk = self.model.configuration["heads"][:2]
        self.model.legacy_aliases = True
        request = self.request("inline", taps=[], quota=0)
        request["params"]["head_sidecars"] = False
        for heads in (None, [], [speed], [speed, risk, dict(risk, name="other")],
                      [dict(speed, unit="km/h"), risk], [speed, dict(risk, output_shape=[1])]):
            if heads is None:
                self.model.configuration.pop("heads")
            else:
                self.model.configuration["heads"] = heads
            with self.subTest(heads=heads):
                with self.assertRaises(WORKER.WorkerError) as caught:
                    self.session.handle(request)
                self.assertEqual(caught.exception.status, "invalid-configuration")
                self.assertEqual(self.model.forward_calls, 0)
                self.assert_no_publication("inline")

    def test_scalar_only_inference_checks_selected_values_and_preserves_default_files(self):
        request = self.request("inline", taps=[], quota=0)
        request["params"]["head_sidecars"] = False
        self.model.legacy_aliases = True
        for value in (torch.tensor(1), torch.tensor([1.0]), float("nan"), float("inf")):
            self.model.override["velocity"] = value
            with self.subTest(value=value):
                with self.assertRaises(WORKER.WorkerError) as caught:
                    self.session.handle(request)
                self.assertEqual(caught.exception.status, "worker-error")
                self.assert_no_publication("inline")
        self.model.override.clear()
        self.model.omit.add("risk")
        with self.assertRaisesRegex(WORKER.WorkerError, "omitted a declared head"):
            self.session.handle(request)
        self.model.omit.clear()
        self.model.override.update(speed_mps=999.0, collision_risk=0.0)
        result = self.session.handle(request)
        self.assertEqual(result["speed_mps"], 2.0)
        self.assertEqual(result["collision_risk"], 0.6)
        self.assertEqual(result["outputs"], [])
        self.assertNotIn("heads", result)
        self.assert_no_publication("inline")
        with self.assertRaises(WORKER.WorkerError) as caught:
            self.infer("zero-quota", taps=[], quota=0)
        self.assertEqual(caught.exception.status, "output-quota-exceeded")
        self.assert_no_publication("zero-quota")
        full = self.infer("sidecars", taps=[])
        self.assertEqual(len(full["outputs"]), 4)
        for name in ("velocity", "risk", "path", "modes"):
            self.head(full, name)

    def test_combined_tap_and_head_quota_counts_serialized_headers_before_publication(self):
        baseline = self.infer("quota-baseline")
        exact = sum(output["bytes"] for output in baseline["outputs"])
        self.assertGreater(exact, sum(self.head(baseline, name).nbytes for name in baseline["heads"]))
        with self.assertRaises(WORKER.WorkerError) as caught:
            self.infer("quota-short", quota=exact - 1)
        self.assertEqual(caught.exception.status, "output-quota-exceeded")
        self.assert_no_publication("quota-short")
        admitted = self.infer("quota-exact", quota=exact)
        self.assertEqual(sum(output["bytes"] for output in admitted["outputs"]), exact)

    def test_head_file_cap_includes_its_npy_header(self):
        # The 144-byte frame and tap files fit; modes contain only 128 data bytes
        # but their complete serialized file is larger than the 200-byte cap.
        with patch.object(WORKER, "MAX_ARRAY_BYTES", 200):
            with self.assertRaises(WORKER.WorkerError) as caught:
                self.infer("head-file-cap")
        self.assertEqual(caught.exception.status, "output-quota-exceeded")
        self.assert_no_publication("head-file-cap")

    def test_head_names_and_tap_names_share_collision_checks_before_forward(self):
        for index, tap in enumerate(("head.velocity", "head.Velocity")):
            before = self.model.forward_calls
            with self.assertRaises(WORKER.WorkerError):
                self.infer(f"tap-head-collision-{index}", taps=[tap])
            self.assertEqual(self.model.forward_calls, before)
            self.assert_no_publication(f"tap-head-collision-{index}")
        original = copy.deepcopy(self.model.configuration["heads"])
        for index, name in enumerate(("velocity", "Velocity")):
            self.model.configuration["heads"] = copy.deepcopy(original)
            self.model.configuration["heads"].append(
                {"name": name, "kind": "speed", "output_shape": [], "unit": "m/s"},
            )
            before = self.model.forward_calls
            with self.assertRaises(WORKER.WorkerError):
                self.infer(f"head-head-collision-{index}")
            self.assertEqual(self.model.forward_calls, before)
            self.assert_no_publication(f"head-head-collision-{index}")

    def test_preexisting_head_file_is_not_overwritten_and_blocks_all_publication(self):
        name = "existing.head.path.npy"
        sentinel = b"existing result must survive"
        (self.scratch / name).write_bytes(sentinel)
        with self.assertRaises(WORKER.WorkerError):
            self.infer("existing")
        self.assertEqual(self.model.forward_calls, 0)
        self.assertEqual((self.scratch / name).read_bytes(), sentinel)
        self.assertEqual(sorted(path.name for path in self.scratch.glob("existing.*")), [name])
        self.assert_no_hooks()

    def test_malformed_head_declarations_refuse_before_model_execution(self):
        valid = {"name": "velocity", "kind": "speed", "output_shape": [], "unit": "m/s"}
        bad = (
            None, {}, "velocity", [None],
            [{"name": "velocity", "output_shape": []}],
            [dict(valid, kind="unregistered-kind")],
            [dict(valid, name="../outside")],
            [dict(valid, name="/host/private/checkpoint")],
            [dict(valid, name="x" * 129)],
            [dict(valid, output_shape=None)],
            [dict(valid, output_shape=[True])],
            [dict(valid, output_shape=[-1])],
            [dict(valid, output_shape=[2**31 + 1])],
            [dict(valid, output_shape=[1] * 7)],
        )
        for index, declarations in enumerate(bad):
            self.model.configuration["heads"] = declarations
            before = self.model.forward_calls
            with self.subTest(index=index), self.assertRaises(WORKER.WorkerError) as caught:
                self.infer(f"invalid-declaration-{index}")
            self.assertEqual(self.model.forward_calls, before)
            self.assertNotIn("/host/private/checkpoint", str(caught.exception))
            self.assert_no_publication(f"invalid-declaration-{index}")

    def test_infer_edit_changes_downstream_trajectory_heads_and_controls_preserve_them(self):
        baseline = self.infer("causal-baseline")
        u = self.stage("u.npy", [[1.0], [0.5]])
        v = self.stage("v.npy", [[1.0], [0.0]])
        anchor = self.stage("anchor.npy", [3.0, 4.0])
        parameters = {"tap": "tap", "alpha": 1.0, "edit": {"u": u, "v": v, "anchor": anchor}}
        edited = self.infer("causal-edited", edit=parameters)
        # (1,2) becomes (3,3), then the actual downstream layer gives (6,9).
        np.testing.assert_array_equal(self.head(edited, "path"), [[6.0, 9.0], [7.0, 9.5], [8.0, 10.0]])
        np.testing.assert_array_equal(self.head(edited, "modes"), [
            [[6.0, 9.0], [7.0, 11.0], [8.0, 13.0], [9.0, 15.0]],
            [[6.0, 9.0], [5.0, 9.5], [4.0, 10.0], [3.0, 10.5]],
        ])
        self.assertEqual(edited["speed_mps"], 6.0)
        zero = self.infer("causal-zero", edit=dict(parameters, alpha=0.0))
        own = self.stage("own-anchor.npy", [1.0, 2.0])
        self_anchor = self.infer(
            "causal-self", edit=dict(parameters, edit={"u": u, "v": v, "anchor": own}),
        )
        later = self.infer("causal-later")
        for control in (zero, self_anchor, later):
            for name in baseline["heads"]:
                original = baseline["heads"][name]["output"]
                result = control["heads"][name]["output"]
                self.assertEqual(result["blake3"], original["blake3"])
                self.assertEqual((self.scratch / result["name"]).read_bytes(),
                                 (self.scratch / original["name"]).read_bytes())
        self.assert_no_hooks()

    def test_one_shot_returns_launcher_scalars_and_tap_files_for_both_head_layouts(self):
        declarations = self.model.configuration["heads"]
        for layout in ("legacy", "declared"):
            with self.subTest(layout=layout):
                self.model.legacy_aliases = layout == "legacy"
                self.model.configuration["heads"] = [] if layout == "legacy" else declarations
                output = self.scratch / layout
                response = WORKER.run_nexar_hf(
                    {"frames_npy": str(self.scratch / self.frames["name"]),
                     "out_dir": str(output), "seed": 7, "tap_layers": ["tap"]},
                    "tiny-local-model", "cpu", model=self.model,
                )
                self.assertEqual(response["speed_mps"], 2.0)
                self.assertEqual(response["collision_risk"], 0.6)
                self.assertNotIn("heads", response)
                self.assertEqual([path.name for path in output.iterdir()], ["tap.npy"])
                np.testing.assert_array_equal(np.load(output / "tap.npy", allow_pickle=False), [[1.0, 2.0]])

    def test_one_shot_rejects_ambiguous_or_incompatible_declared_scalars(self):
        speed, risk = self.model.configuration["heads"][:2]
        for heads in ([speed], [speed, risk, dict(speed, name="other")],
                      [dict(speed, unit="km/h"), risk], [speed, dict(risk, output_shape=[1])]):
            self.model.configuration["heads"] = heads
            output = self.scratch / "invalid"
            with self.subTest(heads=heads), self.assertRaises(WORKER.WorkerError) as caught:
                WORKER.run_nexar_hf(
                    {"frames_npy": str(self.scratch / self.frames["name"]),
                     "out_dir": str(output), "tap_layers": ["tap"]},
                    "tiny-local-model", "cpu", model=self.model,
                )
            self.assertEqual(caught.exception.status, "invalid-configuration")
            self.assertEqual(self.model.forward_calls, 0)
            self.assertFalse(list(output.iterdir()))

    def test_describe_and_inference_use_the_same_read_taps(self):
        self.model.configuration["taps"] = {"read": ["tap"], "write": []}
        self.assertEqual(self.session.describe()["taps"], {"read": ["tap"], "write": []})
        baseline = self.infer("declared-tap")
        before = self.model.forward_calls
        with self.assertRaises(WORKER.WorkerError):
            self.infer("undeclared-project", taps=["project"])
        self.assert_no_publication("undeclared-project")
        # An explicit empty set means the release exposes predictions only.
        self.model.configuration["taps"] = {}
        self.assertEqual(self.session.describe()["taps"]["read"], [])
        with self.assertRaises(WORKER.WorkerError):
            self.infer("no-readable-taps")
        self.assertEqual(self.model.forward_calls, before)
        self.assertEqual(self.infer("predictions-only", taps=[])["speed_mps"], baseline["speed_mps"])
        # Older checkpoints without capability metadata retain module discovery.
        del self.model.configuration["taps"]
        self.assertIn("project", self.session.describe()["taps"]["read"])
        self.assertEqual(self.infer("discovered-project", taps=["project"])["speed_mps"], baseline["speed_mps"])


if __name__ == "__main__":
    unittest.main()

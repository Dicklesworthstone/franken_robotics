"""Activation-edit tests using real CPU PyTorch modules and numeric NPY files.

Only local checkpoint factories are substituted. No released Nexar checkpoint
is used, and these tests do not establish a causal finding about a live model.
"""

from collections import namedtuple
import copy
import importlib.util
import io
from pathlib import Path
import struct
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
    "nexar_wm_edit_worker_under_test", ROOT / "scripts/workers/nexar_wm_worker.py",
)
WORKER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(WORKER)


def raw_npy(header, data=b"", version=1):
    text = repr(header).encode("latin1") + b"\n"
    prefix = b"\x93NUMPY" + bytes((version, 0))
    return prefix + struct.pack("<H" if version == 1 else "<I", len(text)) + text + data


class SequenceTap(torch.nn.Module if torch is not None else object):
    def __init__(self, kind):
        super().__init__()
        self.kind = kind
        self.extra = object()

    def forward(self, value):
        return self.kind((value, self.extra))


class TinyCausalModel(torch.nn.Module if torch is not None else object):
    def __init__(self, *, sequence=None, dtype=None):
        super().__init__()
        self.tap = torch.nn.Identity() if sequence is None else SequenceTap(sequence)
        self.downstream = torch.nn.Linear(2, 2, bias=False, dtype=dtype or torch.float64)
        with torch.no_grad():
            self.downstream.weight.copy_(torch.tensor([[2.0, 0.0], [0.0, 3.0]]))
        self.capabilities = {"read": ["tap", "downstream"], "write": ["tap"]}
        self.config = types.SimpleNamespace(to_dict=lambda: {
            "taps": self.capabilities,
            "input": {"dtype": "<f4" if dtype == torch.float32 else "<f8", "rank": 2},
            "heads": [
                {"name": "speed_mps", "kind": "speed", "output_shape": [], "unit": "m/s"},
                {"name": "collision_risk", "kind": "collision-risk", "output_shape": [], "unit": "1"},
            ],
        })
        self.fail_forward = False
        self.skip_tap = False
        self.preserved_extra = None

    def forward(self, frames):
        hidden = frames if self.skip_tap else self.tap(frames)
        if isinstance(hidden, (tuple, list)):
            self.preserved_extra = hidden[1]
            hidden = hidden[0]
        if self.fail_forward:
            raise RuntimeError("planted forward failure")
        result = self.downstream(hidden)
        return types.SimpleNamespace(
            speed_mps=result[..., 0].mean(),
            collision_risk=result[..., 1].mean() / 10.0,
        )


@unittest.skipUnless(torch is not None and np is not None, "optional CPU torch and NumPy are required")
class ActivationEditTests(unittest.TestCase):
    def setUp(self):
        torch.set_num_threads(1)
        self.temp = tempfile.TemporaryDirectory(prefix="frob-wm-edits-")
        self.addCleanup(self.temp.cleanup)
        self.scratch = Path(self.temp.name)
        self.model = TinyCausalModel()
        transformers = types.ModuleType("transformers")
        transformers.AutoConfig = types.SimpleNamespace(from_pretrained=lambda *a, **k: self.model.config)
        transformers.AutoModel = types.SimpleNamespace(
            from_pretrained=lambda *a, **k: self.model,
            from_config=lambda *a, **k: self.model,
        )
        factory_patch = patch.dict(sys.modules, {"transformers": transformers})
        factory_patch.start()
        self.addCleanup(factory_patch.stop)
        self.session = WORKER.WorkerSession("nexar-hf", "local-test-model", "cpu", 2, str(self.scratch))
        self.addCleanup(self.session.close)
        self.frames = self.stage("frames.npy", [[1.0, 0.0]])
        self.u = self.stage("u.npy", [[1.0], [0.5]])
        self.v = self.stage("v.npy", [[1.0], [0.0]])
        self.anchor = self.stage("anchor.npy", [3.0, 2.0])

    def stage(self, name, values, dtype="<f8"):
        buffer = io.BytesIO()
        np.save(buffer, np.asarray(values, dtype=dtype), allow_pickle=False)
        return self.stage_bytes(name, buffer.getvalue())

    def stage_bytes(self, name, data):
        (self.scratch / name).write_bytes(data)
        return {"name": name, "blake3": WORKER._blake3_module().hash_hex(data)}

    def job(self, job_id, *, edited=True, alpha=1.0, **params):
        arguments = {"seed": 3, "tap_layers": ["tap", "downstream"], "init": "pretrained"}
        if edited:
            arguments.update({
                "tap": "tap", "alpha": alpha,
                "edit": {"u": self.u, "v": self.v, "anchor": self.anchor},
            })
        arguments.update(params)
        return {
            "schema": WORKER.SCHEMA, "job": "infer-edit" if edited else "infer",
            "job_id": job_id, "inputs": [self.frames], "params": arguments,
            "output_quota_bytes": 1024 * 1024,
        }

    def activation(self, result, layer):
        name = next(item["name"] for item in result["outputs"] if item["name"].endswith("." + layer + ".npy"))
        return np.load(self.scratch / name, allow_pickle=False)

    def assert_no_hooks(self):
        self.assertFalse(self.model.tap._forward_hooks)
        self.assertFalse(self.model.downstream._forward_hooks)

    def test_edit_interchange_known_answer_reaches_heads_and_downstream_taps(self):
        result = self.session.handle(self.job("known"))
        np.testing.assert_array_equal(self.activation(result, "tap"), [[3.0, 1.0]])
        np.testing.assert_array_equal(self.activation(result, "downstream"), [[6.0, 3.0]])
        self.assertEqual(result["speed_mps"], 6.0)
        self.assertEqual(result["collision_risk"], 0.3)
        self.assertEqual(result["job"], "infer-edit")
        self.assertEqual(result["edit"]["tap"], "tap")
        self.assertRegex(result["edit"]["blake3"], r"^[0-9a-f]{64}$")
        for output in result["outputs"]:
            data = (self.scratch / output["name"]).read_bytes()
            self.assertEqual(len(data), output["bytes"])
            self.assertEqual(WORKER._blake3_module().hash_hex(data), output["blake3"])
        self.assert_no_hooks()
        downstream_only = self.session.handle(self.job("downstream-only", tap_layers=["downstream"]))
        self.assertEqual(downstream_only["speed_mps"], 6.0)
        self.assertEqual(len(downstream_only["outputs"]), 3)
        np.testing.assert_array_equal(self.activation(downstream_only, "downstream"), [[6.0, 3.0]])
        self.assert_no_hooks()

    def test_read_tap_is_a_snapshot_before_downstream_inplace_mutation(self):
        class InPlaceDouble(torch.nn.Module):
            def forward(self, value):
                return value.mul_(2.0)

        self.model.downstream = InPlaceDouble()
        result = self.session.handle(self.job("inplace"))
        np.testing.assert_array_equal(self.activation(result, "tap"), [[3.0, 1.0]])
        np.testing.assert_array_equal(self.activation(result, "downstream"), [[6.0, 2.0]])
        self.assertEqual(result["speed_mps"], 6.0)
        self.assertEqual(result["collision_risk"], 0.2)
        self.assert_no_hooks()

    def test_edit_zero_and_self_anchor_controls_restore_normal_inference(self):
        base = self.session.handle(self.job("base", edited=False))
        zero = self.stage("zero.npy", [[0.0], [0.0]])
        own = self.stage("own.npy", [[1.0, 0.0]])
        zero_result = self.session.handle(self.job("zero", edit={"u": zero, "v": self.v, "anchor": self.anchor}))
        self_result = self.session.handle(self.job("self", edit={"u": self.u, "v": self.v, "anchor": own}))
        after = self.session.handle(self.job("after", edited=False))
        for result in (zero_result, self_result, after):
            self.assertEqual(result["speed_mps"], base["speed_mps"])
            self.assertEqual(result["collision_risk"], base["collision_risk"])
            self.assertEqual(
                [item["blake3"] for item in result["outputs"]],
                [item["blake3"] for item in base["outputs"]],
            )
        self.assert_no_hooks()

    def test_edit_alpha_sweep_and_tokenwise_anchors(self):
        identities = []
        for index, alpha in enumerate((0.0, 0.5, 1.0)):
            result = self.session.handle(self.job(f"dose-{index}", alpha=alpha))
            np.testing.assert_array_equal(self.activation(result, "tap"), [[1.0 + 2.0 * alpha, alpha]])
            identities.append(result["edit"]["blake3"])
        self.assertEqual(len(set(identities)), 3)
        self.frames = self.stage("frames-two.npy", [[1.0, 0.0], [2.0, 4.0]])
        anchors = self.stage("anchors-two.npy", [[3.0, 2.0], [6.0, 10.0]])
        result = self.session.handle(self.job("tokens", edit={"u": self.u, "v": self.v, "anchor": anchors}))
        np.testing.assert_array_equal(self.activation(result, "tap"), [[3.0, 1.0], [6.0, 6.0]])

    def test_raw_coordinate_edit_matches_standardized_interchange(self):
        # UWM-08: D=diag(2, 1/2), mean=(1,1); U_raw=D U,
        # V_raw=D^-1 V. Standardized (1,0)->(3,1) maps to (3,1)->(7,1.5).
        self.frames = self.stage("raw-frames.npy", [[3.0, 1.0]])
        u = self.stage("raw-u.npy", [[2.0], [0.25]])
        v = self.stage("raw-v.npy", [[0.5], [0.0]])
        anchor = self.stage("raw-anchor.npy", [7.0, 2.0])
        result = self.session.handle(self.job("raw-coordinates", edit={"u": u, "v": v, "anchor": anchor}))
        np.testing.assert_array_equal(self.activation(result, "tap"), [[7.0, 1.5]])

    def test_edit_identity_depends_on_content_tap_and_dose_not_filenames(self):
        first = self.session.handle(self.job("identity-1"))
        renamed = {role: self.stage_bytes("copy-" + desc["name"], (self.scratch / desc["name"]).read_bytes())
                   for role, desc in (("u", self.u), ("v", self.v), ("anchor", self.anchor))}
        second = self.session.handle(self.job("identity-2", edit=renamed))
        self.assertEqual(first["edit"]["blake3"], second["edit"]["blake3"])
        different = self.stage("other-anchor.npy", [4.0, 2.0])
        third = self.session.handle(self.job("identity-3", edit={"u": self.u, "v": self.v, "anchor": different}))
        self.assertNotEqual(first["edit"]["blake3"], third["edit"]["blake3"])
        self.model.capabilities["write"].append("downstream")
        fourth = self.session.handle(self.job("identity-4", tap="downstream"))
        self.assertNotEqual(first["edit"]["blake3"], fourth["edit"]["blake3"])

    def test_edit_hook_preserves_tuple_and_list_outputs(self):
        for index, kind in enumerate((tuple, list)):
            with self.subTest(kind=kind):
                self.session.close()
                self.model = TinyCausalModel(sequence=kind)
                result = self.session.handle(self.job(f"sequence-{index}"))
                self.assertEqual(result["speed_mps"], 6.0)
                self.assertIs(self.model.preserved_extra, self.model.tap.extra)
                self.assert_no_hooks()

    def test_custom_sequence_types_are_refused_without_changing_their_structure(self):
        pair = namedtuple("TapPair", ("activation", "metadata"))

        class TapList(list):
            pass

        for index, constructor in enumerate((lambda values: pair(*values), TapList)):
            self.session.close()
            self.model = TinyCausalModel(sequence=constructor)
            with self.assertRaises(WORKER.WorkerError) as caught:
                self.session.handle(self.job(f"custom-sequence-{index}"))
            self.assertIn("unsupported sequence", str(caught.exception))
            self.assert_no_hooks()
            self.assertFalse(list(self.scratch.glob(f"custom-sequence-{index}.*")))
            ordinary = self.session.handle(self.job(f"custom-read-{index}", edited=False))
            self.assertEqual(ordinary["speed_mps"], 2.0)
            self.assertIs(self.model.preserved_extra, self.model.tap.extra)
            self.assert_no_hooks()

    def test_edit_requires_explicit_read_and_write_declarations(self):
        original = copy.deepcopy(self.model.capabilities)
        for index, capabilities in enumerate(({}, {"read": ["tap"]}, {"write": ["tap"]},
                                               {"read": ["tap"], "write": []},
                                               {"read": ["downstream"], "write": ["tap"]})):
            self.model.capabilities = capabilities
            with self.subTest(capabilities=capabilities), self.assertRaises(WORKER.WorkerError):
                self.session.handle(self.job(f"undeclared-{index}"))
            self.assert_no_hooks()
        self.model.capabilities = original
        description = self.session.describe()
        self.assertEqual(description["taps"]["write"], ["tap"])
        self.assertEqual(self.session.handle(self.job("declared"))["speed_mps"], 6.0)

    def test_rank1_edit_enforces_declared_write_tap_capabilities(self):
        def rank1_job(job_id: str, *, tap: str = "tap", tap_layers=None):
            return {
                "schema": WORKER.SCHEMA,
                "job": "infer-edit",
                "job_id": job_id,
                "inputs": [self.frames],
                "params": {
                    "seed": 7,
                    "tap_layers": ["tap"] if tap_layers is None else tap_layers,
                    "edit": {"tap": tap, "mode": "add", "direction": [1.0, 0.0], "scale": 10.0, "bias": 0.0},
                },
            }

        # Positive control: declared readable & writable tap succeeds with rank-1 add.
        # Baseline frames [[1, 2]] -> speed_mps = 1 * 2 = 2.0; +10 on coord 0 -> (1 + 10) * 2 = 22.0.
        declared = self.session.handle(rank1_job("rank1-declared"))
        self.assertEqual(declared["speed_mps"], 22.0)
        self.assert_no_hooks()

        # Negative controls: undeclared internal module, read-only tap, or empty write list must refuse.
        original = copy.deepcopy(self.model.capabilities)
        try:
            with self.assertRaises(WORKER.WorkerError) as undeclared:
                self.session.handle(rank1_job("rank1-undeclared-module", tap="downstream", tap_layers=[]))
            self.assertEqual(undeclared.exception.status, "unsupported-edit")
            self.assert_no_hooks()
            self.assertFalse(list(self.scratch.glob("rank1-undeclared-module.*")))

            for index, capabilities in enumerate((
                {},
                {"read": ["tap"]},
                {"read": ["tap"], "write": []},
                {"read": ["downstream"], "write": ["tap"]},
            )):
                self.model.capabilities = capabilities
                with self.subTest(capabilities=capabilities), self.assertRaises(WORKER.WorkerError) as caught:
                    self.session.handle(rank1_job(f"rank1-disallowed-{index}", tap="tap", tap_layers=[]))
                self.assertEqual(caught.exception.status, "unsupported-edit")
                self.assert_no_hooks()
                self.assertFalse(list(self.scratch.glob(f"rank1-disallowed-{index}.*")))
        finally:
            self.model.capabilities = original

    def test_edit_unfired_tap_and_forward_failure_publish_no_outputs_and_remove_hooks(self):
        self.model.skip_tap = True
        with self.assertRaises(WORKER.WorkerError):
            self.session.handle(self.job("unfired", tap_layers=[]))
        self.assert_no_hooks()
        self.model.skip_tap = False
        self.model.fail_forward = True
        with self.assertRaises(RuntimeError):
            self.session.handle(self.job("failure"))
        self.assert_no_hooks()
        self.assertFalse(list(self.scratch.glob("failure.*")))
        self.assertFalse(list(self.scratch.glob("unfired.*")))
        self.model.fail_forward = False
        result = self.session.handle(self.job("recovered", edited=False))
        self.assertEqual(result["speed_mps"], 2.0)

    def test_edit_digest_mismatch_quota_and_bad_dimensions_are_recoverable(self):
        wrong_digest = dict(self.u, blake3="0" * 64)
        wrong_width = self.stage("wrong-width.npy", [[1.0], [2.0], [3.0]])
        wrong_rank = self.stage("wrong-rank.npy", [1.0, 2.0])
        empty = self.stage("empty.npy", np.empty((2, 0)))
        wrong_anchor = self.stage("wrong-anchor.npy", [[3.0, 2.0], [5.0, 6.0]])
        bad_factors = (
            {"u": wrong_digest, "v": self.v, "anchor": self.anchor},
            {"u": wrong_width, "v": self.v, "anchor": self.anchor},
            {"u": wrong_rank, "v": self.v, "anchor": self.anchor},
            {"u": empty, "v": empty, "anchor": self.anchor},
            {"u": self.u, "v": self.v, "anchor": wrong_anchor},
        )
        for index, edit in enumerate(bad_factors):
            with self.subTest(index=index), self.assertRaises(WORKER.WorkerError):
                self.session.handle(self.job(f"bad-{index}", edit=edit))
            self.assertFalse(list(self.scratch.glob(f"bad-{index}.*")))
            self.assert_no_hooks()
        for index, alpha in enumerate((-1, 1.1, True, "0.5", float("nan"), float("inf"))):
            with self.subTest(alpha=alpha), self.assertRaises(WORKER.WorkerError):
                self.session.handle(self.job(f"alpha-{index}", alpha=alpha))
        quota_job = self.job("quota")
        quota_job["output_quota_bytes"] = 1
        with self.assertRaises(WORKER.WorkerError):
            self.session.handle(quota_job)
        self.assertFalse(list(self.scratch.glob("quota.*")))
        self.assertEqual(self.session.handle(self.job("good"))["speed_mps"], 6.0)

    def test_capture_quota_is_enforced_before_serialization(self):
        request = self.job("capture-quota")
        # Each requested tap is 16 bytes, but their cumulative capture is 32.
        request["output_quota_bytes"] = 20
        with patch.object(np, "save", side_effect=AssertionError("serialization must not start")):
            with self.assertRaises(WORKER.WorkerError) as caught:
                self.session.handle(request)
        self.assertEqual(caught.exception.status, "output-quota-exceeded")
        self.assert_no_hooks()
        self.assertFalse(list(self.scratch.glob("capture-quota.*")))

    def test_live_frames_are_the_exact_bytes_that_passed_digest_verification(self):
        original = self.session._verified_input

        def replace_after_verification(descriptor, **kwargs):
            result = original(descriptor, **kwargs)
            if descriptor["name"] == self.frames["name"]:
                buffer = io.BytesIO()
                np.save(buffer, np.array([[1000.0, 1000.0]]), allow_pickle=False)
                (self.scratch / descriptor["name"]).write_bytes(buffer.getvalue())
            return result

        with patch.object(self.session, "_verified_input", side_effect=replace_after_verification):
            result = self.session.handle(self.job("snapshot", edited=False))
        self.assertEqual(result["speed_mps"], 2.0)
        self.assertEqual(result["collision_risk"], 0.0)

    def test_serialized_tap_cap_refuses_before_any_file_is_published(self):
        self.frames = self.stage("f32-frames.npy", [[1.0, 0.0]], dtype="<f4")
        self.model = TinyCausalModel(dtype=torch.float32)
        # The authenticated f32 input fits; the f64 tap payload plus its NPY
        # header does not, even though the raw 16-byte activation fits easily.
        cap = (self.scratch / self.frames["name"]).stat().st_size
        with patch.object(WORKER, "MAX_ARRAY_BYTES", cap):
            with self.assertRaises(WORKER.WorkerError) as caught:
                self.session.handle(self.job("serialized-cap", edited=False))
        self.assertEqual(caught.exception.status, "output-quota-exceeded")
        self.assertFalse(list(self.scratch.glob("serialized-cap.*")))
        self.assert_no_hooks()

    def test_zero_edit_retains_tensor_identity_and_nonzero_cast_overflow_refuses(self):
        zero = self.stage("zeros.npy", [[0.0], [0.0]])
        params = self.job("unused", edit={"u": zero, "v": self.v, "anchor": self.anchor})["params"]
        edit = self.session._load_edit(params)
        tensor = torch.tensor([[1.0, -0.0]], dtype=torch.float32)
        self.assertIs(WORKER._apply_activation_edit(tensor, edit), tensor)
        alpha_zero = self.session._load_edit(self.job("unused", alpha=0.0)["params"])
        self.assertIs(WORKER._apply_activation_edit(tensor, alpha_zero), tensor)
        huge = self.stage("huge.npy", [[1e40], [0.0]])
        edit = self.session._load_edit(
            self.job("unused", edit={"u": huge, "v": self.v, "anchor": self.anchor})["params"],
        )
        with self.assertRaises(WORKER.WorkerError):
            WORKER._apply_activation_edit(tensor, edit)

    def test_lowrank_intermediate_is_bounded_before_multiplication(self):
        u = self.stage("wide-u.npy", np.ones((2, 20)))
        v = self.stage("wide-v.npy", np.ones((2, 20)))
        edit = self.session._load_edit(self.job("unused", edit={"u": u, "v": v, "anchor": self.anchor})["params"])
        with patch.object(WORKER, "MAX_ARRAY_BYTES", 512):
            with self.assertRaises(WORKER.WorkerError):
                WORKER._apply_activation_edit(torch.ones((4, 2), dtype=torch.float64), edit)

    def test_finite_inputs_that_overflow_edit_arithmetic_are_refused(self):
        huge = self.stage("enormous.npy", [[1e308], [1e308]])
        with self.assertRaises(WORKER.WorkerError):
            self.session.handle(self.job("overflow", edit={"u": huge, "v": huge, "anchor": self.anchor}))
        self.assert_no_hooks()
        self.assertFalse(list(self.scratch.glob("overflow.*")))

    def test_bounded_npy_reader_accepts_v1_v2_f32_f64_and_fortran_layout(self):
        for version in (1, 2):
            for dtype in ("<f4", "<f8"):
                with self.subTest(version=version, dtype=dtype):
                    array = np.array([[1.0, 2.0], [3.0, 4.0]], dtype=dtype, order="F")
                    payload = raw_npy(
                        {"descr": dtype, "fortran_order": True, "shape": (2, 2)},
                        array.tobytes(order="F"), version,
                    )
                    parsed = WORKER._read_npy_bytes(payload)
                    np.testing.assert_array_equal(parsed, array)

    def test_bounded_npy_reader_accepts_scalar_and_empty_arrays(self):
        scalar = raw_npy(
            {"descr": "<f8", "fortran_order": False, "shape": ()},
            struct.pack("<d", 2.5),
        )
        parsed = WORKER._read_npy_bytes(scalar)
        self.assertEqual(parsed.shape, ())
        self.assertEqual(float(parsed), 2.5)
        empty = raw_npy({"descr": "<f8", "fortran_order": False, "shape": (0, 2)})
        self.assertEqual(WORKER._read_npy_bytes(empty).shape, (0, 2))

    def test_bounded_npy_reader_rejects_object_dtype_overflow_nonfinite_and_trailing_bytes(self):
        valid_header = {"descr": "<f8", "fortran_order": False, "shape": (1,)}
        valid = raw_npy(valid_header, struct.pack("<d", 1.0))
        bad_payloads = (
            raw_npy(dict(valid_header, descr="|O"), b"not a pickle"),
            raw_npy(dict(valid_header, descr=[("field", "<f8")]), b""),
            raw_npy(dict(valid_header, descr=">f8"), struct.pack(">d", 1.0)),
            raw_npy(dict(valid_header, shape=(True,)), struct.pack("<d", 1.0)),
            raw_npy(dict(valid_header, shape=(2**31 + 1,)), b""),
            raw_npy(dict(valid_header, shape=(2**30, 2**30)), b""),
            raw_npy(dict(valid_header, shape=(1,) * 7), struct.pack("<d", 1.0)),
            raw_npy(dict(valid_header, fortran_order=1), struct.pack("<d", 1.0)),
            raw_npy(dict(valid_header, shape=(2,)), struct.pack("<d", 1.0)),
            raw_npy(valid_header, struct.pack("<d", float("nan"))),
            raw_npy(valid_header, struct.pack("<d", float("inf"))),
            valid + b"trailing",
            valid[:-1],
            b"\x93NUMPY\x02\x00" + struct.pack("<I", 65537) + b" " * 65537,
            raw_npy(valid_header, struct.pack("<d", 1.0), version=3),
        )
        for index, payload in enumerate(bad_payloads):
            with self.subTest(index=index), self.assertRaises(WORKER.WorkerError):
                WORKER._read_npy_bytes(payload)


if __name__ == "__main__":
    unittest.main()

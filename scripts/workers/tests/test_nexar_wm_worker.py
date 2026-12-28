"""Real subprocess tests for the Track-A worker; all model data is synthetic.

These tests exercise the shipped worker and its files, not a stand-in worker.
They do not constitute verification of a released Nexar checkpoint.
"""

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import select
import struct
import subprocess
import sys
import tempfile
import time
import unittest
from types import SimpleNamespace
from unittest import mock


ROOT = Path(__file__).resolve().parents[3]
WORKER = ROOT / "scripts/workers/nexar_wm_worker.py"
BLAKE3_PATH = ROOT / "tools/oracle/design_canon/blake3_ref.py"
SPEC = importlib.util.spec_from_file_location("worker_test_blake3", BLAKE3_PATH)
BLAKE3 = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BLAKE3)


def frame(value):
    body = json.dumps(value, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return struct.pack("<I", len(body)) + body


def npy_bytes(values, shape):
    """Construct an independent NPY v1 fixture using the public file layout."""
    header = repr({"descr": "<f8", "fortran_order": False, "shape": shape})
    header += " " * ((64 - (10 + len(header) + 1) % 64) % 64) + "\n"
    encoded = header.encode("ascii")
    return (
        b"\x93NUMPY\x01\x00"
        + struct.pack("<H", len(encoded))
        + encoded
        + struct.pack("<" + "d" * len(values), *values)
    )


class WorkerDeviceTests(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location("frob_device_test", WORKER)
        self.worker = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.worker)

    def test_auto_prefers_cuda_then_mps_then_cpu_and_honors_explicit_device(self):
        for cuda, mps, expected in [(True, True, "cuda"), (False, True, "mps"), (False, False, "cpu")]:
            torch = SimpleNamespace(
                cuda=SimpleNamespace(is_available=lambda: cuda),
                backends=SimpleNamespace(mps=SimpleNamespace(is_available=lambda: mps)),
            )
            with self.subTest(cuda=cuda, mps=mps), mock.patch.dict(sys.modules, {"torch": torch}):
                self.assertEqual(self.worker._resolve_device("auto"), expected)
        with mock.patch.dict(sys.modules, {"torch": None}):
            for device in ("cpu", "mps", "cuda", "cuda:3"):
                self.assertEqual(self.worker._resolve_device(device), device)

    def test_description_reports_loaded_parameter_or_buffer_device_and_synthetic_cpu(self):
        with tempfile.TemporaryDirectory(prefix="frob-wm-device-") as scratch:
            session = self.worker.WorkerSession("nexar-hf", "", "auto", 16, scratch)
            for device, has_parameter in [("cpu", True), ("mps:0", True), ("cuda:3", True), ("cuda:2", False)]:
                tensor = SimpleNamespace(device=device)
                model = SimpleNamespace(
                    config=SimpleNamespace(model_type="badas3"),
                    parameters=lambda: iter([tensor] if has_parameter else []),
                    buffers=lambda: iter([] if has_parameter else [tensor]),
                )
                session._model = model
                with self.subTest(device=device, has_parameter=has_parameter), mock.patch.object(
                    self.worker, "_describe_badas3", return_value={"model_type": "badas3"}
                ):
                    self.assertEqual(session.describe()["device"], device)
            self.assertEqual(self.worker._model_device(SimpleNamespace(), "cpu"), "cpu")
            synthetic = self.worker.WorkerSession("synthetic", "", "cuda:3", 16, scratch)
            self.assertEqual(synthetic.describe()["device"], "cpu")


@unittest.skipUnless(importlib.util.find_spec("torch"), "requires PyTorch")
class WorkerTensorTransferTests(unittest.TestCase):
    def test_heads_and_edited_activations_round_trip_at_model_precision(self):
        import numpy as np
        import torch

        spec = importlib.util.spec_from_file_location("frob_tensor_transfer_test", WORKER)
        worker = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(worker)
        for device in ["cpu"] + (["mps"] if torch.backends.mps.is_available() else []):
            with self.subTest(device=device):
                activation = torch.tensor([[1.5, -2.0]], dtype=torch.float32, device=device)
                head = worker._head_array({"pose": activation}, {"name": "pose", "output_shape": [1, 2]})
                self.assertEqual(head.dtype, np.float64)
                np.testing.assert_array_equal(head, [[1.5, -2.0]])
                axis = np.array([[1.0], [0.0]])
                edited = worker._apply_activation_edit(activation, {
                    "u": axis, "v": axis, "anchor": np.zeros(2), "alpha": 0.5,
                })
                self.assertEqual((edited.dtype, edited.device), (activation.dtype, activation.device))
                for tensor, expected in [(edited, [[0.75, -2.0]]), (activation, [[1.5, -2.0]])]:
                    recovered = worker._head_array({"pose": tensor}, {"name": "pose", "output_shape": [1, 2]})
                    np.testing.assert_array_equal(recovered, expected)


class WorkerFileDigestTests(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location("frob_file_digest_test", WORKER)
        self.worker = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.worker)
        temp = tempfile.TemporaryDirectory(prefix="frob-wm-digests-")
        self.addCleanup(temp.cleanup)
        self.scratch = Path(temp.name)
        self.path = self.scratch / "frames.npy"
        self.reference = self.worker.WorkerSession("synthetic", "", "cpu", 16, temp.name)
        self.live = self.worker.WorkerSession("nexar-hf", "", "cpu", 16, temp.name)

    @unittest.skipUnless(importlib.util.find_spec("blake3"), "optional native blake3 unavailable")
    def test_native_matches_reference_across_block_chunk_and_read_boundaries(self):
        lengths = (0, 1, 63, 64, 65, 1023, 1024, 1025, 2048, 2**20 - 1, 2**20, 2**20 + 1)
        pattern = bytes(range(251)) * (lengths[-1] // 251 + 1)
        for length in lengths:
            with self.subTest(length=length):
                data = pattern[:length]
                self.path.write_bytes(data)
                reference = self.reference._file_digests(self.path.name)
                self.assertEqual(reference[1:], (hashlib.blake2b(data, digest_size=32).digest(), length))
                with mock.patch.object(self.worker, "_blake3_module", side_effect=AssertionError):
                    self.assertEqual(self.live._file_digests(self.path.name), reference)

    def test_live_falls_back_to_reference_without_the_optional_binding(self):
        data = b"camera\x00bytes" * 105
        self.path.write_bytes(data)
        expected = (BLAKE3.hash_hex(data), hashlib.blake2b(data, digest_size=32).digest(), len(data))
        with mock.patch.dict(sys.modules, {"blake3": None}):
            self.assertEqual(self.live._file_digests(self.path.name), expected)

    def test_both_modes_refuse_missing_nonregular_and_oversized_inputs(self):
        self.path.write_bytes(b"camera")
        (self.scratch / "link").symlink_to(self.path)
        (self.scratch / "directory").mkdir()
        os.mkfifo(self.scratch / "pipe")
        with (self.scratch / "huge").open("wb") as sparse:
            sparse.truncate(self.worker.MAX_ARRAY_BYTES + 1)
        for session in (self.reference, self.live):
            for name in ("missing", "link", "directory", "pipe", "huge"):
                with self.subTest(mode=session.mode, name=name):
                    with self.assertRaises(self.worker.WorkerError) as refused:
                        session._file_digests(name)
                    self.assertEqual(refused.exception.status, "invalid-input")

    def test_path_replacement_keeps_hashing_the_open_file_and_growth_remains_bounded(self):
        read = os.read
        original = b"original pixels"
        replacement = self.scratch / "next.npy"

        def rotate_before_read(fd, count):
            if replacement.exists():
                replacement.replace(self.path)
            return read(fd, count)

        def append_before_read(fd, count):
            if self.path.stat().st_size == len(original):
                with self.path.open("ab") as growing:
                    growing.write(b"x")
            return read(fd, count)

        expected = (
            BLAKE3.hash_hex(original), hashlib.blake2b(original, digest_size=32).digest(), len(original)
        )
        for session in (self.reference, self.live):
            with self.subTest(mode=session.mode):
                self.path.write_bytes(original)
                replacement.write_bytes(b"next frame pixels")
                with mock.patch.object(os, "read", rotate_before_read):
                    self.assertEqual(session._file_digests(self.path.name), expected)
                self.assertEqual(self.path.read_bytes(), b"next frame pixels")

                self.path.write_bytes(original)
                with mock.patch.object(self.worker, "MAX_ARRAY_BYTES", len(original)):
                    with mock.patch.object(os, "read", append_before_read):
                        with self.assertRaises(self.worker.WorkerError) as refused:
                            session._file_digests(self.path.name)
                self.assertEqual(refused.exception.status, "invalid-input")


class WorkerProtocolTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="frob-wm-protocol-")
        self.addCleanup(self.temp.cleanup)
        self.scratch = Path(self.temp.name)
        self.frames = self.scratch / "frames.npy"
        self.frames.write_bytes(npy_bytes([0.5] * 64, (16, 4)))
        self.digest = BLAKE3.hash_hex(self.frames.read_bytes())

    def start_worker(self, *extra):
        proc = subprocess.Popen(
            [
                sys.executable,
                str(WORKER),
                "--mode", "synthetic",
                "--serve",
                "--scratch-dir", str(self.scratch),
                *extra,
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            bufsize=0,
        )

        def cleanup():
            if proc.poll() is None:
                proc.kill()
            proc.communicate(timeout=5)

        self.addCleanup(cleanup)
        return proc

    def read_response(self, proc):
        # This is a protocol deadline, not a latency gate. Allow cold process
        # startup on a busy test host without allowing an unbounded pipe read.
        deadline = time.monotonic() + 15

        def read_exact(size):
            result = bytearray()
            while len(result) < size:
                left = deadline - time.monotonic()
                if left <= 0 or not select.select([proc.stdout], [], [], left)[0]:
                    self.fail("worker did not return a complete framed response within 15s")
                chunk = os.read(proc.stdout.fileno(), size - len(result))
                if not chunk:
                    detail = proc.stderr.read().decode("utf-8", errors="replace")
                    self.fail("worker closed stdout before response: " + detail)
                result.extend(chunk)
            return bytes(result)

        size = struct.unpack("<I", read_exact(4))[0]
        self.assertLessEqual(size, 1024 * 1024)
        raw = read_exact(size)
        result = json.loads(raw)
        self.assertEqual(raw, json.dumps(result, sort_keys=True, separators=(",", ":")).encode())
        self.assertEqual(result["schema"], "frob.wm.ipc/1")
        self.assertEqual(result["authorization"], {
            "execution_authorized": False,
            "hardware_safety_signoff": False,
            "sim_to_real_certified": False,
        })
        return result

    def request(self, proc, request):
        proc.stdin.write(frame(request))
        proc.stdin.flush()
        return self.read_response(proc)

    def job(self, kind="infer", job_id="window-1", **changes):
        value = {
            "schema": "frob.wm.ipc/1",
            "job": kind,
            "job_id": job_id,
            "inputs": [{"name": "frames.npy", "blake3": self.digest}] if kind == "infer" else [],
            "params": {
                "seed": 42,
                "tap_layers": ["block_mid", "block_final"],
                "init": "pretrained",
                "init_seed": 0,
            } if kind == "infer" else {},
            "output_quota_bytes": 1024 * 1024,
        }
        value.update(changes)
        return value

    def assert_refusal(self, response):
        self.assertNotEqual(response["status"], "ok")
        self.assertEqual(response["outputs"], [])
        self.assertEqual(response["error"]["code"], "FROB-REF-513")
        self.assertNotIn(str(self.scratch), json.dumps(response))

    def test_ipc_describe_repeated_infer_and_shutdown_keep_one_process(self):
        proc = self.start_worker()
        description = self.request(proc, self.job("describe", "describe-1"))
        self.assertEqual(description["status"], "ok")
        self.assertEqual(description["model_mode"], "synthetic")
        self.assertEqual(description["description"]["device"], "cpu")
        self.assertEqual(description["outputs"], [])
        self.assertIn("heads", description["description"])
        first = self.request(proc, self.job())
        second = self.request(proc, self.job(job_id="window-2"))
        for response in (first, second):
            self.assertEqual(response["status"], "ok")
            self.assertEqual(response["model_mode"], "synthetic")
            self.assertEqual(response["device"], "cpu")
            self.assertIsNone(proc.poll())
            self.assertGreater(response["speed_mps"], 0)
            self.assertGreaterEqual(response["collision_risk"], 0)
            self.assertLessEqual(response["collision_risk"], 1)
            self.assertEqual(len(response["outputs"]), 2)
            for output in response["outputs"]:
                self.assertEqual(Path(output["name"]).name, output["name"])
                data = (self.scratch / output["name"]).read_bytes()
                self.assertEqual(output["bytes"], len(data))
                self.assertEqual(output["blake3"], BLAKE3.hash_hex(data))
                self.assertTrue(data.startswith(b"\x93NUMPY\x01\x00"))
        self.assertEqual(first["speed_mps"], second["speed_mps"])
        self.assertEqual(first["collision_risk"], second["collision_risk"])
        self.assertEqual(
            [item["blake3"] for item in first["outputs"]],
            [item["blake3"] for item in second["outputs"]],
        )
        stopped = self.request(proc, self.job("shutdown", "stop-1"))
        self.assertEqual(stopped["status"], "ok")
        self.assertEqual(proc.wait(timeout=5), 0)
        self.assertEqual(proc.stdout.read(), b"")

    def test_ipc_legacy_one_shot_preserves_filenames_and_exits_with_open_stdin(self):
        proc = subprocess.Popen(
            [sys.executable, str(WORKER), "--mode", "synthetic"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
        )

        def cleanup():
            if proc.poll() is None:
                proc.kill()
            proc.communicate(timeout=5)

        self.addCleanup(cleanup)
        out_dir = self.scratch / "legacy-output"
        response = self.request(proc, {
            "schema": "frob.wm.ipc/1",
            "frames_npy": str(self.frames),
            "out_dir": str(out_dir),
            "seed": "18446744073709551615",
            "tap_layers": ["encoder/block_0", "block_final"],
        })
        self.assertEqual(response["model_mode"], "synthetic")
        self.assertEqual(proc.wait(timeout=5), 0)
        self.assertTrue((out_dir / "encoder_block_0.npy").is_file())
        self.assertTrue((out_dir / "block_final.npy").is_file())
        self.assertEqual(proc.stdout.read(), b"")

    def test_ipc_digest_mismatch_does_not_poison_following_request(self):
        proc = self.start_worker()
        response = self.request(proc, self.job(inputs=[{"name": "frames.npy", "blake3": "0" * 64}]))
        self.assert_refusal(response)
        self.assertEqual(response["status"], "input-digest-mismatch")
        self.assertEqual(sorted(p.name for p in self.scratch.iterdir()), ["frames.npy"])
        good = self.request(proc, self.job(job_id="good-after-mismatch"))
        self.assertEqual(good["status"], "ok")

    def test_ipc_quota_refuses_before_publishing_any_output(self):
        proc = self.start_worker()
        response = self.request(proc, self.job(output_quota_bytes=1))
        self.assert_refusal(response)
        self.assertEqual(sorted(p.name for p in self.scratch.iterdir()), ["frames.npy"])

    def test_ipc_scratch_names_cannot_escape_or_select_symlinks(self):
        proc = self.start_worker()
        (self.scratch / "link.npy").symlink_to(self.frames)
        for index, name in enumerate(("../frames.npy", "/tmp/frames.npy", "a/b.npy", "a\\b.npy", "..", "link.npy")):
            with self.subTest(name=name):
                response = self.request(proc, self.job(
                    job_id=f"unsafe-{index}", inputs=[{"name": name, "blake3": self.digest}],
                ))
                self.assert_refusal(response)

    def test_ipc_duplicate_output_names_are_refused_before_writing(self):
        proc = self.start_worker()
        for taps in (["block", "block"], ["a/b", "a_b"], ["Block", "block"]):
            with self.subTest(taps=taps):
                job = self.job(params={"seed": 42, "tap_layers": taps, "init": "pretrained", "init_seed": 0})
                self.assert_refusal(self.request(proc, job))
        self.assertEqual(sorted(p.name for p in self.scratch.iterdir()), ["frames.npy"])

    def test_ipc_existing_outputs_are_not_overwritten(self):
        proc = self.start_worker()
        request = self.job()
        first = self.request(proc, request)
        self.assertEqual(first["status"], "ok")
        paths = [self.scratch / item["name"] for item in first["outputs"]]
        original = [p.read_bytes() for p in paths]
        self.assert_refusal(self.request(proc, request))
        self.assertEqual([p.read_bytes() for p in paths], original)

    def test_ipc_seed_is_a_u64_not_a_lossy_float_or_bool(self):
        proc = self.start_worker()
        for value in (-1, 2**64, 1.5, True, "-1", "1.5", "18446744073709551616"):
            with self.subTest(seed=value):
                params = {"seed": value, "tap_layers": [], "init": "pretrained", "init_seed": 0}
                self.assert_refusal(self.request(proc, self.job(params=params)))
        for index, value in enumerate((0, 2**64 - 1, "18446744073709551615")):
            params = {"seed": value, "tap_layers": [], "init": "pretrained", "init_seed": 0}
            self.assertEqual(self.request(proc, self.job(job_id=f"valid-{index}", params=params))["status"], "ok")

    def test_ipc_unknown_jobs_and_unavailable_random_initialization_are_explicit(self):
        proc = self.start_worker()
        for kind in ("shell", "download"):
            self.assert_refusal(self.request(proc, self.job(kind=kind)))
        # Even with a well-formed params.edit, synthetic mode declares zero write taps and MUST refuse
        # rather than returning a fake edit_applied confirmation.
        edit_params = {
            "seed": 42,
            "tap_layers": ["blocks.11"],
            "init": "pretrained",
            "init_seed": 0,
            "edit": {"tap": "blocks.11", "mode": "add", "direction": [1.0, 0.0, 0.0, 0.0], "scale": 1.0},
        }
        self.assert_refusal(self.request(proc, self.job(kind="infer-edit", job_id="edit-syn", params=edit_params)))
        params = {"seed": 42, "tap_layers": [], "init": "random", "init_seed": 0}
        self.assert_refusal(self.request(proc, self.job(params=params)))

    def test_ipc_synthetic_worker_explicitly_has_no_causal_write_taps(self):
        proc = self.start_worker()
        description = self.request(proc, self.job("describe", "capabilities"))
        self.assertEqual(description["description"]["taps"]["write"], [])
        request = self.job(job_id="synthetic-edit")
        request["job"] = "infer-edit"
        response = self.request(proc, request)
        self.assert_refusal(response)
        self.assertEqual(response["job"], "infer-edit")
        self.assertEqual(response["status"], "unsupported-job")
        self.assertEqual(sorted(p.name for p in self.scratch.iterdir()), ["frames.npy"])
        self.assertEqual(self.request(proc, self.job(job_id="after-edit-refusal"))["status"], "ok")

    def test_ipc_host_paths_are_not_accepted_by_persistent_protocol(self):
        proc = self.start_worker()
        legacy = {"schema": "frob.wm.ipc/1", "frames_npy": str(self.frames), "out_dir": str(self.scratch)}
        self.assert_refusal(self.request(proc, legacy))
        self.assert_refusal(self.request(proc, self.job(command="ignored-shell-command")))

    def test_ipc_malformed_json_is_refused_then_stream_recovers(self):
        proc = self.start_worker()
        bodies = (
            b"[]",
            b"null",
            b"\xff",
            b'{"schema":"frob.wm.ipc/1","schema":"frob.wm.ipc/1"}',
            b'{"schema":"frob.wm.ipc/1","params":{"seed":1,"\\u0073eed":2}}',
            b'{"schema":"frob.wm.ipc/1","params":{"seed":NaN}}',
        )
        for body in bodies:
            with self.subTest(body=body):
                proc.stdin.write(struct.pack("<I", len(body)) + body)
                proc.stdin.flush()
                self.assert_refusal(self.read_response(proc))
        self.assertEqual(self.request(proc, self.job("describe", "after-bad-json"))["status"], "ok")

    def test_ipc_fragmented_frames_and_eof_work_without_shutdown(self):
        proc = self.start_worker()
        data = frame(self.job("describe", "fragmented"))
        for piece in (data[:1], data[1:3], data[3:9], data[9:]):
            proc.stdin.write(piece)
            proc.stdin.flush()
        self.assertEqual(self.read_response(proc)["status"], "ok")
        proc.stdin.close()
        proc.stdin = None
        self.assertEqual(proc.wait(timeout=5), 0)
        self.assertEqual(proc.stdout.read(), b"")

    def test_ipc_fatal_framing_has_bounded_sanitized_errors(self):
        for payload in (b"\x01\x00", struct.pack("<I", 1024 * 1024 + 1), struct.pack("<I", 9) + b"{}"):
            with self.subTest(payload=payload):
                proc = subprocess.run(
                    [sys.executable, str(WORKER), "--serve", "--scratch-dir", str(self.scratch)],
                    input=payload, capture_output=True, timeout=15,
                )
                self.assertNotEqual(proc.returncode, 0)
                self.assertEqual(proc.stdout, b"")
                self.assertNotIn(b"Traceback", proc.stderr)
                self.assertNotIn(str(self.scratch).encode(), proc.stderr)

    def test_nexar_output_preflight_refuses_missing_taps_and_non_finite_scalars(self):
        spec = importlib.util.spec_from_file_location("nexar_wm_worker_under_test", WORKER)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)

        self.assertEqual(
            mod._validate_nexar_outputs(["a", "b"], {"a": [1.0], "b": [2.0]}, 12.5, 0.2),
            (12.5, 0.2),
        )
        with self.assertRaises(mod.WorkerError):
            mod._validate_nexar_outputs(["a", "b"], {"a": [1.0]}, 12.5, 0.2)
        for bad_speed, bad_risk in ((float("nan"), 0.2), (float("inf"), 0.2), (10.0, float("-inf"))):
            with self.assertRaises(mod.WorkerError):
                mod._validate_nexar_outputs(["a"], {"a": [1.0]}, bad_speed, bad_risk)

    def test_badas3_describe_includes_invocations_and_honors_config_taps(self):
        from types import SimpleNamespace

        spec = importlib.util.spec_from_file_location("nexar_wm_worker_badas_caps", WORKER)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)

        def make_stub_badas3(extra_cfg: dict | None = None):
            cfg_dict = {"model_type": "badas3", "backbone": {"num_hidden_layers": 2}}
            if extra_cfg:
                cfg_dict.update(extra_cfg)
            cfg = SimpleNamespace(
                model_type="badas3",
                backbone={"num_hidden_layers": 2},
                num_frames=4,
                fps=8.0,
                image_size=32,
                feature_dim=64,
                pose={"steps": 5},
                trajectory={"num_modes": 6, "horizon_steps": 8},
                dt=0.1,
                to_dict=lambda: dict(cfg_dict),
            )
            modules = {
                "": object(),
                "encoder": object(),
                "encoder.layer.0": object(),
                "encoder.layer.1": object(),
                "pool": object(),
                "extra": object(),
            }
            return SimpleNamespace(config=cfg, named_modules=lambda: modules.items())

        # Default BADAS3: read, write, and invocations all agree between describe and _model_tap_capabilities.
        default_model = make_stub_badas3()
        desc = mod._describe_badas3(default_model)
        caps = mod._model_tap_capabilities(default_model)
        self.assertEqual(desc["taps"]["read"], ["encoder.layer.0", "encoder.layer.1", "pool"])
        self.assertEqual(desc["taps"]["write"], ["encoder.layer.0", "encoder.layer.1", "pool"])
        self.assertEqual(
            desc["taps"]["invocations"],
            {"encoder.layer.0": 0, "encoder.layer.1": 0, "pool": 0},
        )
        self.assertEqual({k: v for k, v in desc["taps"].items() if k != "token_layout"}, caps)

        # Explicit config.taps: describe and _model_tap_capabilities must stay synchronized.
        explicit_taps = {
            "read": ["encoder.layer.1"],
            "write": ["encoder.layer.1"],
            "invocations": {"encoder.layer.1": 0},
        }
        custom_model = make_stub_badas3({"taps": explicit_taps})
        custom_desc = mod._describe_badas3(custom_model)
        custom_caps = mod._model_tap_capabilities(custom_model)
        self.assertEqual(custom_desc["taps"]["read"], ["encoder.layer.1"])
        self.assertEqual(custom_desc["taps"]["write"], ["encoder.layer.1"])
        self.assertEqual(custom_desc["taps"]["invocations"], {"encoder.layer.1": 0})
        self.assertEqual({k: v for k, v in custom_desc["taps"].items() if k != "token_layout"}, custom_caps)

    def test_load_numeric_npy_bounds_crafted_headers_and_rank1_edit_handles_huge_ints(self):
        import io
        import tracemalloc

        spec = importlib.util.spec_from_file_location("nexar_wm_worker_npy_rank1", WORKER)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)

        # Rank-1 spec must refuse huge JSON integers cleanly as invalid-request (never uncaught OverflowError).
        ok_spec = mod.WorkerSession._rank1_edit_spec(
            {"tap": "pool", "mode": "add", "direction": [1.0], "scale": 2, "bias": -0.5}
        )
        self.assertEqual(ok_spec, {"tap": "pool", "mode": "add", "scale": 2.0, "bias": -0.5})
        for bad_edit in (
            {"tap": "pool", "mode": "add", "direction": [1.0], "scale": 10**400},
            {"tap": "pool", "mode": "add", "direction": [1.0], "bias": 10**400},
            {"tap": "pool", "mode": "add", "direction": [1.0], "scale": True},
            {"tap": "pool", "mode": "add", "direction": [1.0], "bias": float("nan")},
        ):
            with self.subTest(bad_edit=bad_edit):
                with self.assertRaises(mod.WorkerError) as cm:
                    mod.WorkerSession._rank1_edit_spec(bad_edit)
                self.assertEqual(cm.exception.status, "invalid-request")
        with self.assertRaises(mod.WorkerError) as cm_dir:
            mod._finite_float(10**400, "direction")
        self.assertEqual(cm_dir.exception.status, "invalid-request")

        try:
            import numpy as np
        except ImportError:
            return

        # Positive observable: bounded uint8 and float32 NPY arrays load cleanly.
        rgb = np.arange(2 * 4 * 4 * 3, dtype=np.uint8).reshape((2, 4, 4, 3))
        buf = io.BytesIO()
        np.save(buf, rgb, allow_pickle=False)
        loaded = mod._load_numeric_npy(io.BytesIO(buf.getvalue()))
        np.testing.assert_array_equal(loaded, rgb)

        def crafted_npy(descr: str, shape: tuple[int, ...]) -> bytes:
            hdr = f"{{'descr': {descr!r}, 'fortran_order': False, 'shape': {shape!r}, }}\n".encode("latin1")
            return b"\x93NUMPY\x01\x00" + struct.pack("<H", len(hdr)) + hdr

        # Planted negatives: crafted 80-byte headers claiming 400 MiB or 6.94 EiB must fail
        # immediately as invalid-input without pre-allocating memory or leaking MemoryError.
        for label, payload in (
            ("400mb_eof", crafted_npy("<f8", (10000, 5000))),
            ("exabyte_oom", crafted_npy("<f8", (10**9, 10**9))),
            ("empty_array", crafted_npy("|u1", (0, 3))),
            ("string_dtype", crafted_npy("<U4", (1,)) + b"a\x00\x00\x00" * 4),
        ):
            with self.subTest(case=label):
                tracemalloc.start()
                try:
                    with self.assertRaises(mod.WorkerError) as cm_npy:
                        mod._load_numeric_npy(io.BytesIO(payload))
                    _, peak = tracemalloc.get_traced_memory()
                finally:
                    tracemalloc.stop()
                self.assertEqual(cm_npy.exception.status, "invalid-input")
                self.assertLess(peak, 1024 * 1024, f"{label}: unexpected peak allocation {peak}")

    def test_rank1_edit_fn_preserves_float64_and_refuses_overflow_or_bad_tensors(self):
        try:
            import torch
        except ImportError:
            self.skipTest("requires PyTorch")

        spec = importlib.util.spec_from_file_location("nexar_wm_worker_rank1_torch", WORKER)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)

        # Positive observable: zero add edit on float64 preserves full 53-bit mantissa precision.
        x64 = torch.tensor([[1.0 + 1e-12, -2.0 + 3e-13]], dtype=torch.float64)
        noop = mod._rank1_edit_fn({"mode": "add", "scale": 0.0, "bias": 0.0}, [1.0, 0.0])
        out64 = noop(x64)
        self.assertEqual(out64.dtype, torch.float64)
        self.assertTrue(torch.equal(out64, x64))

        # Planted negatives: float32 overflow, non-floating tensor, 0-D tensor, and NaN tap all refuse as invalid-edit.
        huge_add = mod._rank1_edit_fn({"mode": "add", "scale": 1e39, "bias": 0.0}, [1.0])
        with self.assertRaises(mod.WorkerError) as cm_ov:
            huge_add(torch.tensor([[1.0]], dtype=torch.float32))
        self.assertEqual(cm_ov.exception.status, "invalid-edit")

        valid_add = mod._rank1_edit_fn({"mode": "add", "scale": 1.0, "bias": 0.0}, [1.0])
        for bad_tensor in (
            torch.tensor([[1]], dtype=torch.int64),
            torch.tensor(1.0, dtype=torch.float32),
            torch.tensor([[float("nan")]], dtype=torch.float32),
        ):
            with self.subTest(bad_tensor=bad_tensor):
                with self.assertRaises(mod.WorkerError) as cm_bad:
                    valid_add(bad_tensor)
                self.assertEqual(cm_bad.exception.status, "invalid-edit")


if __name__ == "__main__":
    unittest.main()

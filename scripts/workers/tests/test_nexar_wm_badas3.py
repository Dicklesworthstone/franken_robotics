"""Tests for the BADAS 3.0 Track-A worker adapter (`scripts/workers/nexar_wm_worker.py`).

Uses a real tiny `BADAS3Model` saved to a temporary local checkpoint directory to verify:
- `describe` release-fact reporting (input contract, 4 heads, read/write taps, decoder=false)
- `infer` on both raw uint8 RGB `(T, H, W, 3)` frames and preprocessed `(1, 3, T, H, W)` tensors
- `pool_tokens=True` pooled token taps (`[1, D]`) and raw token taps (`[1, N, D]`)
- `init="random"` seeded reproducibility and clean mode switching
- `infer-edit` (`UWM-08`) forward-hook `add` and `erase` interventions with inline and hash-checked `.npy` directions
- Clean hook cleanup and refusal of malformed inputs without publishing output files

When `FROB_TEST_LIVE_BADAS3=1` and a local BADAS 3.0 checkpoint directory is available
(`BADAS3_MODEL` or `/Volumes/SANDISK_SSD/scratch/badas3-3.10.0`), also verifies the real
1.04B checkpoint end-to-end over framed `frob.wm.ipc/1` stdio IPC.
"""

import importlib.util
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

try:
    import numpy as np
    import torch
    from badas3 import BADAS3Config, BADAS3Model
except ImportError:
    np = None
    torch = None
    BADAS3Config = None
    BADAS3Model = None


ROOT = Path(__file__).resolve().parents[3]
WORKER = ROOT / "scripts/workers/nexar_wm_worker.py"


def _tiny_badas3_config():
    return BADAS3Config(
        backbone={
            "hidden_size": 64,
            "num_hidden_layers": 2,
            "num_attention_heads": 4,
            "mlp_ratio": 2.0,
            "crop_size": 32,
            "frames_per_clip": 4,
            "patch_size": 16,
            "tubelet_size": 2,
            "in_chans": 3,
            "qkv_bias": True,
            "layer_norm_eps": 1e-6,
            "hidden_act": "gelu",
            "attn_implementation": "sdpa",
            "name": "tiny-badas3-test",
        },
        feature_dim=64,
        num_frames=4,
        fps=8.0,
        image_size=32,
        token_grid=(2, 2, 2),
        pool=2,
        trajectory={
            "num_modes": 6,
            "horizon_steps": 8,
            "control_dim": 2,
            "hidden": 32,
            "num_heads": 4,
            "num_layers": 1,
            "past_pose_len": 20,
            "past_pose_dim": 7,
            "representation": "a_kappa_unicycle",
        },
        pose={"depth": 1, "degree": 1, "hidden": 32, "steps": 5},
        speed={"depth": 1, "hidden": 32},
        risk={"hidden": 32, "num_heads": 4},
        stitcher={"width": 32, "num_layers": 1, "num_heads": 2, "context_windows": 2, "stride_s": 0.5},
    )


def _send_frame(stream, payload: dict) -> None:
    raw = json.dumps(payload, sort_keys=True, separators=(",", ":")).encode("utf-8")
    stream.write(struct.pack("<I", len(raw)) + raw)
    stream.flush()


def _recv_frame(stream) -> dict:
    hdr = stream.read(4)
    if len(hdr) != 4:
        raise AssertionError(f"truncated IPC frame header: {hdr!r}")
    length = struct.unpack("<I", hdr)[0]
    body = stream.read(length)
    if len(body) != length:
        raise AssertionError(f"truncated IPC body: expected {length}, got {len(body)}")
    return json.loads(body.decode("utf-8"))


@unittest.skipUnless(
    BADAS3Model is not None and torch is not None and np is not None,
    "optional badas3, NumPy, and Torch packages are required",
)
class Badas3WorkerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._tmpdir = tempfile.TemporaryDirectory(prefix="frob-wm-badas3-ckpt-")
        cls.ckpt_dir = Path(cls._tmpdir.name) / "tiny-badas3"
        torch.manual_seed(777)
        cfg = _tiny_badas3_config()
        model = BADAS3Model(cfg).eval()
        model.save_pretrained(cls.ckpt_dir)

    @classmethod
    def tearDownClass(cls):
        cls._tmpdir.cleanup()

    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="frob-wm-badas3-scratch-")
        self.addCleanup(tmp.cleanup)
        self.scratch = Path(tmp.name)
        spec = importlib.util.spec_from_file_location("frob_badas3_worker_test", WORKER)
        self.worker = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.worker)
        self.session = self.worker.WorkerSession(
            "nexar-hf", str(self.ckpt_dir), "cpu", 64, str(self.scratch),
        )
        self.addCleanup(self.session.close)

    def _save_input(self, name: str, arr: "np.ndarray") -> tuple[str, str]:
        path = self.scratch / name
        np.save(path, arr, allow_pickle=False)
        digest = self.worker._blake3_module().hash_hex(path.read_bytes())
        return name, digest

    def _assert_no_hooks(self):
        self.assertIsNotNone(self.session._model)
        for mod in self.session._model.modules():
            self.assertEqual(len(mod._forward_hooks), 0)

    def test_describe_reports_exact_badas3_release_facts(self):
        resp = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "describe",
            "job_id": "desc-1",
            "inputs": [],
            "params": {},
        })
        self.assertEqual(resp["status"], "ok")
        desc = resp["description"]
        self.assertEqual(desc["model_type"], "badas3")
        self.assertEqual(desc["input"]["num_frames"], 4)
        self.assertEqual(desc["input"]["fps_num"], 8)
        self.assertEqual(desc["input"]["width"], 32)
        self.assertEqual(desc["input"]["height"], 32)
        self.assertEqual(desc["input"]["resize"], "squash_area")
        self.assertFalse(desc["decoder"]["has_video_decoder"])
        self.assertTrue(desc["supports_random_init"])
        self.assertEqual(desc["latent_dim"], 64)
        self.assertEqual(desc["taps"]["read"], ["encoder.layer.0", "encoder.layer.1", "pool"])
        self.assertEqual(desc["taps"]["write"], ["encoder.layer.0", "encoder.layer.1", "pool"])
        head_shapes = {h["name"]: h["output_shape"] for h in desc["heads"]}
        self.assertEqual(head_shapes, {
            "speed_mps": [1],
            "risk_prob": [1],
            "pose_xy": [6, 2],
            "trajectory_xy": [6, 8, 2],
        })

    def test_sensor_speed_conditions_native_trajectory_integration(self):
        from badas3.modeling_badas3 import integrate_forward_stopping

        rgb = np.zeros((4, 32, 32, 3), dtype=np.uint8)
        name, digest = self._save_input("robot.npy", rgb)
        base = {"schema": "frob.wm.ipc/1", "job": "infer", "job_id": "robot",
                "inputs": [{"name": name, "blake3": digest}]}
        video = self.session.handle({**base, "params": {}})
        self.assertEqual(video["speed_source"], "head")
        self.assertEqual(video["speed_mps"], video["speed_head_mps"])
        controls = torch.tensor(video["trajectory_controls"])
        self.assertEqual(tuple(controls.shape), (6, 8, 2))
        for speed in (0, 0.875):
            with self.subTest(speed=speed):
                result = self.session.handle({**base, "params": {"sensor_speed_mps": speed}})
                self.assertEqual(result["speed_source"], "sensor")
                self.assertEqual(result["speed_mps"], speed)
                self.assertEqual(result["speed_head_mps"], video["speed_head_mps"])
                self.assertEqual(result["trajectory_controls"], video["trajectory_controls"])
                self.assertEqual(result["collision_risk"], video["collision_risk"])
                self.assertEqual(result["trajectory_dt_s"], 0.1)
                expected = integrate_forward_stopping(controls, torch.full((6,), float(speed)), 0.1)
                np.testing.assert_allclose(result["trajectory_xy"], expected.numpy(), rtol=1e-5, atol=1e-6)
                self.assertNotEqual(result["trajectory_xy"], video["trajectory_xy"])
        for invalid in (-1, None, True, "1.5", float("nan"), float("inf"), 1e39, 10**400):
            with self.subTest(invalid=invalid), self.assertRaises(self.worker.WorkerError) as e:
                self.session.handle({**base, "params": {"sensor_speed_mps": invalid}})
            self.assertEqual(e.exception.status, "invalid-request")

    def test_infer_raw_rgb_and_preprocessed_taps_and_determinism(self):
        rng = np.random.default_rng(12)
        rgb = rng.integers(0, 256, size=(4, 48, 64, 3), dtype=np.uint8)
        rgb_name, rgb_b3 = self._save_input("rgb.npy", rgb)

        r1 = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer",
            "job_id": "rgb-1",
            "inputs": [{"name": rgb_name, "blake3": rgb_b3}],
            "params": {"seed": 42, "tap_layers": ["encoder.layer.1", "pool"], "pool_tokens": True},
        })
        r2 = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer",
            "job_id": "rgb-2",
            "inputs": [{"name": rgb_name, "blake3": rgb_b3}],
            "params": {"seed": 42, "tap_layers": ["encoder.layer.1", "pool"], "pool_tokens": True},
        })
        self.assertEqual(r1["model_mode"], "badas3")
        self.assertEqual(r1["speed_mps"], r2["speed_mps"])
        self.assertEqual(r1["collision_risk"], r2["collision_risk"])
        self.assertEqual(r1["trajectory_xy"], r2["trajectory_xy"])
        self.assertEqual(r1["pose_xy"], r2["pose_xy"])
        self.assertEqual(len(r1["trajectory_xy"]), 6)
        self.assertEqual(len(r1["trajectory_xy"][0]), 8)
        self.assertEqual(len(r1["pose_xy"]), 6)
        self.assertAlmostEqual(sum(r1["trajectory_mode_probs"]), 1.0, places=6)
        self.assertEqual(set(r1["heads"]), {"speed_mps", "risk_prob", "pose_xy", "trajectory_xy"})

        # Pooled taps must have shape (1, 64).
        tap_l1 = np.load(self.scratch / r1["outputs"][0]["name"], allow_pickle=False)
        tap_pool = np.load(self.scratch / r1["outputs"][1]["name"], allow_pickle=False)
        self.assertEqual(tap_l1.shape, (1, 64))
        self.assertEqual(tap_pool.shape, (1, 64))

        # Raw (unpooled) taps preserve full token grid (1, 8, 64) and (1, 2, 64).
        r_raw = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer",
            "job_id": "rgb-raw",
            "inputs": [{"name": rgb_name, "blake3": rgb_b3}],
            "params": {"seed": 42, "tap_layers": ["encoder.layer.1", "pool"], "pool_tokens": False},
        })
        raw_l1 = np.load(self.scratch / r_raw["outputs"][0]["name"], allow_pickle=False)
        raw_pool = np.load(self.scratch / r_raw["outputs"][1]["name"], allow_pickle=False)
        self.assertEqual(raw_l1.shape, (1, 8, 64))
        self.assertEqual(raw_pool.shape, (1, 2, 64))
        np.testing.assert_allclose(raw_l1.mean(axis=1), tap_l1, rtol=1e-12, atol=1e-12)
        self._assert_no_hooks()

    def test_negotiated_head_files_match_inline_inference_and_edited_predictions(self):
        name, digest = self._save_input("frames.npy", np.zeros((1, 3, 4, 32, 32), dtype=np.float32))
        inputs = [{"name": name, "blake3": digest}]
        description = self.session.describe()
        self.assertIs(description["head_sidecars"], True)
        baseline = self.session.handle({
            "schema": "frob.wm.ipc/1", "job": "infer", "job_id": "old", "inputs": inputs,
            "params": {"tap_layers": ["pool"]},
        })
        self.assertEqual([item["name"] for item in baseline["outputs"]], ["old.pool.npy"])
        self.assertTrue(all("output" not in head for head in baseline["heads"].values()))

        for job in ("infer", "infer-edit"):
            with self.subTest(job=job):
                params = {"tap_layers": ["pool"], "head_sidecars": True}
                if job == "infer-edit":
                    direction = np.zeros(64)
                    direction[0], direction[7] = 1.0, -0.5
                    params["edit"] = {"tap": "encoder.layer.1", "mode": "add", "scale": 5, "direction": direction.tolist()}
                response = self.session.handle({
                    "schema": "frob.wm.ipc/1", "job": job, "job_id": job, "inputs": inputs,
                    "params": params,
                })
                self.assertEqual(response["outputs"][0]["name"], f"{job}.pool.npy")
                self.assertEqual(len(response["outputs"]), 1 + len(description["heads"]))
                self.assertEqual(response["model_mode"], "badas3")
                for declaration, descriptor in zip(description["heads"], response["outputs"][1:], strict=True):
                    head = declaration["name"]
                    record = response["heads"][head]
                    self.assertEqual(descriptor, record["output"])
                    self.assertEqual(descriptor["name"], f"{job}.head.{head}.npy")
                    path = self.scratch / descriptor["name"]
                    self.assertEqual(descriptor["bytes"], path.stat().st_size)
                    self.assertEqual(descriptor["blake3"], self.worker._blake3_module().hash_hex(path.read_bytes()))
                    observed = np.load(path, allow_pickle=False)
                    self.assertEqual(observed.dtype, np.dtype("<f8"))
                    self.assertEqual(list(observed.shape), declaration["output_shape"])
                    self.assertEqual(record["shape"], declaration["output_shape"])
                    self.assertEqual(record["kind"], declaration["kind"])
                    np.testing.assert_array_equal(observed.ravel(), record["values"])
                    inline = response["collision_risk" if head == "risk_prob" else head]
                    np.testing.assert_array_equal(observed, np.asarray(inline).reshape(observed.shape))
                    if job == "infer":
                        self.assertEqual(record["values"], baseline["heads"][head]["values"])
                if job == "infer-edit":
                    self.assertNotEqual(response["speed_mps"], baseline["speed_mps"])

    def test_head_sidecars_refuse_shape_drift_and_shared_quota_before_publication(self):
        name, digest = self._save_input("frames.npy", np.zeros((1, 3, 4, 32, 32), dtype=np.float32))
        request = {
            "schema": "frob.wm.ipc/1", "job": "infer", "job_id": "measured",
            "inputs": [{"name": name, "blake3": digest}],
            "params": {"tap_layers": ["pool"], "head_sidecars": True},
        }
        normal = self.session.handle(request)
        total = sum(item["bytes"] for item in normal["outputs"])
        with self.assertRaises(self.worker.WorkerError) as quota:
            self.session.handle({**request, "job_id": "limited", "output_quota_bytes": total - 1})
        self.assertEqual(quota.exception.status, "output-quota-exceeded")
        self.assertFalse(list(self.scratch.glob("limited.*")))

        # A second batch row must never be silently dropped to force a per-window shape.
        def duplicate_pose_batch(_module, _inputs, output):
            return {**output, "pose_xy": output.pose_xy.repeat(2, 1, 1)}

        handle = self.session._model.register_forward_hook(duplicate_pose_batch)
        try:
            with self.assertRaisesRegex(self.worker.WorkerError, "head shape"):
                self.session.handle({**request, "job_id": "drift"})
            self.assertFalse(list(self.scratch.glob("drift.*")))
        finally:
            handle.remove()
        self._assert_no_hooks()

    def test_random_init_reproducible_and_distinct_from_pretrained(self):
        x = np.linspace(-1.0, 1.0, 1 * 3 * 4 * 32 * 32, dtype=np.float32).reshape(1, 3, 4, 32, 32)
        x_name, x_b3 = self._save_input("preproc.npy", x)

        pre = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer",
            "job_id": "pre-1",
            "inputs": [{"name": x_name, "blake3": x_b3}],
            "params": {"seed": 1, "init": "pretrained", "tap_layers": ["pool"], "pool_tokens": True},
        })
        rnd1 = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer",
            "job_id": "rnd-1",
            "inputs": [{"name": x_name, "blake3": x_b3}],
            "params": {"seed": 1, "init": "random", "init_seed": 99, "tap_layers": ["pool"], "pool_tokens": True},
        })
        rnd2 = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer",
            "job_id": "rnd-2",
            "inputs": [{"name": x_name, "blake3": x_b3}],
            "params": {"seed": 1, "init": "random", "init_seed": 99, "tap_layers": ["pool"], "pool_tokens": True},
        })
        self.assertEqual(rnd1["speed_mps"], rnd2["speed_mps"])
        self.assertNotEqual(pre["speed_mps"], rnd1["speed_mps"])
        self.assertEqual(rnd1["initialization"], {"mode": "random", "seed": "99"})

    def test_infer_edit_modifies_write_tap_and_leaves_clean_baseline(self):
        x = np.zeros((1, 3, 4, 32, 32), dtype=np.float32)
        x_name, x_b3 = self._save_input("zeros.npy", x)
        direction = np.zeros((64,), dtype=np.float64)
        direction[0] = 1.0
        direction[7] = -0.5
        dir_name, dir_b3 = self._save_input("dir.npy", direction)

        base = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer",
            "job_id": "edit-base",
            "inputs": [{"name": x_name, "blake3": x_b3}],
            "params": {"seed": 5, "tap_layers": ["pool"], "pool_tokens": True},
        })
        added = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer-edit",
            "job_id": "edit-add",
            "inputs": [
                {"name": x_name, "blake3": x_b3},
                {"name": dir_name, "blake3": dir_b3},
            ],
            "params": {
                "seed": 5,
                "tap_layers": ["pool"],
                "pool_tokens": True,
                "edit": {"tap": "encoder.layer.1", "mode": "add", "direction_input": dir_name, "scale": 5.0},
            },
        })
        erased = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer-edit",
            "job_id": "edit-erase",
            "inputs": [{"name": x_name, "blake3": x_b3}],
            "params": {
                "seed": 5,
                "tap_layers": ["pool"],
                "pool_tokens": True,
                "edit": {"tap": "pool", "mode": "erase", "direction": direction.tolist(), "bias": 0.0},
            },
        })
        after = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer",
            "job_id": "edit-after",
            "inputs": [{"name": x_name, "blake3": x_b3}],
            "params": {"seed": 5, "tap_layers": ["pool"], "pool_tokens": True},
        })
        self.assertEqual(added["edit_applied"], {"tap": "encoder.layer.1", "mode": "add"})
        self.assertNotEqual(base["speed_mps"], added["speed_mps"])
        self.assertEqual(base["speed_mps"], after["speed_mps"])
        self.assertEqual(base["trajectory_xy"], after["trajectory_xy"])
        # Verify erasure annihilates component along `direction` at `pool`!
        erased_pool = np.load(self.scratch / erased["outputs"][0]["name"], allow_pickle=False).reshape(-1)
        u_hat = direction / np.linalg.norm(direction)
        self.assertLess(abs(float(np.dot(erased_pool, u_hat))), 1e-5)
        self._assert_no_hooks()

    def test_short_window_and_undeclared_write_tap_refuse_cleanly(self):
        short_rgb = np.zeros((2, 32, 32, 3), dtype=np.uint8)
        short_name, short_b3 = self._save_input("short.npy", short_rgb)
        with self.assertRaises(self.worker.WorkerError):
            self.session.handle({
                "schema": "frob.wm.ipc/1",
                "job": "infer",
                "job_id": "short-1",
                "inputs": [{"name": short_name, "blake3": short_b3}],
                "params": {"seed": 1, "tap_layers": ["pool"]},
            })
        self.assertFalse(list(self.scratch.glob("short-1.*")))

        x = np.zeros((1, 3, 4, 32, 32), dtype=np.float32)
        x_name, x_b3 = self._save_input("x_ok.npy", x)
        with self.assertRaises(self.worker.WorkerError):
            self.session.handle({
                "schema": "frob.wm.ipc/1",
                "job": "infer-edit",
                "job_id": "bad-tap",
                "inputs": [{"name": x_name, "blake3": x_b3}],
                "params": {
                    "seed": 1,
                    "tap_layers": ["pool"],
                    "edit": {"tap": "speed_head", "mode": "add", "direction": [1.0] * 64, "scale": 1.0},
                },
            })
        self.assertFalse(list(self.scratch.glob("bad-tap.*")))
        self._assert_no_hooks()

        # Boolean scale and .npz archive masquerading as frames/direction must refuse cleanly.
        with self.assertRaises(self.worker.WorkerError) as cm_bool:
            self.session.handle({
                "schema": "frob.wm.ipc/1",
                "job": "infer-edit",
                "job_id": "bad-bool-scale",
                "inputs": [{"name": x_name, "blake3": x_b3}],
                "params": {
                    "seed": 1,
                    "tap_layers": ["pool"],
                    "edit": {"tap": "pool", "mode": "add", "direction": [1.0] * 64, "scale": True},
                },
            })
        self.assertEqual(cm_bool.exception.status, "invalid-request")

        npz_path = self.scratch / "bad_archive.npz"
        np.savez(npz_path, frames=x)
        npz_b3 = self.worker._blake3_module().hash_hex(npz_path.read_bytes())
        with self.assertRaises(self.worker.WorkerError) as cm_npz:
            self.session.handle({
                "schema": "frob.wm.ipc/1",
                "job": "infer",
                "job_id": "bad-npz",
                "inputs": [{"name": "bad_archive.npz", "blake3": npz_b3}],
                "params": {"seed": 1, "tap_layers": ["pool"]},
            })
        self.assertEqual(cm_npz.exception.status, "invalid-input")

        # NaN float input and corrupt non-npy bytes must refuse with invalid-input (not worker-error).
        nan_name, nan_b3 = self._save_input("nan_frames.npy", np.array([[[np.nan]]], dtype=np.float32))
        with self.assertRaises(self.worker.WorkerError) as cm_nan:
            self.session.handle({
                "schema": "frob.wm.ipc/1",
                "job": "infer",
                "job_id": "bad-nan",
                "inputs": [{"name": nan_name, "blake3": nan_b3}],
                "params": {"seed": 1, "tap_layers": ["pool"]},
            })
        self.assertEqual(cm_nan.exception.status, "invalid-input")

        junk_path = self.scratch / "junk.npy"
        junk_path.write_bytes(b"not-a-valid-npy-file")
        junk_b3 = self.worker._blake3_module().hash_hex(junk_path.read_bytes())
        with self.assertRaises(self.worker.WorkerError) as cm_junk:
            self.session.handle({
                "schema": "frob.wm.ipc/1",
                "job": "infer",
                "job_id": "bad-junk",
                "inputs": [{"name": "junk.npy", "blake3": junk_b3}],
                "params": {"seed": 1, "tap_layers": ["pool"]},
            })
        self.assertEqual(cm_junk.exception.status, "invalid-input")

        # infer-edit with direction_input listed BEFORE frames in `inputs` must still select frames cleanly,
        # and duplicate input names must be refused as invalid-request.
        dir_name, dir_b3 = self._save_input("dir_rev.npy", np.ones((64,), dtype=np.float64))
        resp_rev = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer-edit",
            "job_id": "rev-order",
            "inputs": [
                {"name": dir_name, "blake3": dir_b3},
                {"name": x_name, "blake3": x_b3},
            ],
            "params": {
                "seed": 1,
                "tap_layers": ["pool"],
                "edit": {"tap": "pool", "mode": "add", "direction_input": dir_name, "scale": 0.5},
            },
        })
        self.assertEqual(resp_rev["status"], "ok")
        self.assertEqual(resp_rev["edit_applied"]["tap"], "pool")

        with self.assertRaises(self.worker.WorkerError) as cm_dup:
            self.session.handle({
                "schema": "frob.wm.ipc/1",
                "job": "infer-edit",
                "job_id": "dup-in",
                "inputs": [
                    {"name": dir_name, "blake3": dir_b3},
                    {"name": dir_name, "blake3": dir_b3},
                ],
                "params": {
                    "seed": 1,
                    "tap_layers": ["pool"],
                    "edit": {"tap": "pool", "mode": "add", "direction_input": dir_name, "scale": 0.5},
                },
            })
        self.assertEqual(cm_dup.exception.status, "invalid-request")
        self._assert_no_hooks()

    def test_uwm12_float32_0_255_rgb_matches_uint8_bit_identically_and_refuses_bad_ranges(self):
        rng = np.random.default_rng(123)
        rgb_u8 = rng.integers(0, 256, size=(4, 48, 64, 3), dtype=np.uint8)
        rgb_f32 = rgb_u8.astype(np.float32)  # exact UWM-12 imported <f4 0..=255 representation
        rgb_norm = rgb_f32 / 255.0

        u8_name, u8_b3 = self._save_input("uwm12_u8.npy", rgb_u8)
        f32_name, f32_b3 = self._save_input("uwm12_f32.npy", rgb_f32)
        norm_name, norm_b3 = self._save_input("uwm12_norm.npy", rgb_norm)
        direction = np.linspace(-0.5, 0.5, 64, dtype=np.float64)

        r_u8 = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer",
            "job_id": "uwm12-u8",
            "inputs": [{"name": u8_name, "blake3": u8_b3}],
            "params": {"seed": 17, "tap_layers": ["encoder.layer.1", "pool"], "pool_tokens": True},
        })
        r_f32 = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer",
            "job_id": "uwm12-f32",
            "inputs": [{"name": f32_name, "blake3": f32_b3}],
            "params": {"seed": 17, "tap_layers": ["encoder.layer.1", "pool"], "pool_tokens": True},
        })
        self.assertEqual(r_f32["speed_mps"], r_u8["speed_mps"])
        self.assertEqual(r_f32["collision_risk"], r_u8["collision_risk"])
        self.assertEqual(r_f32["pose_xy"], r_u8["pose_xy"])
        self.assertEqual(r_f32["trajectory_xy"], r_u8["trajectory_xy"])
        for out_u8, out_f32 in zip(r_u8["outputs"], r_f32["outputs"]):
            a_u8 = np.load(self.scratch / out_u8["name"], allow_pickle=False)
            a_f32 = np.load(self.scratch / out_f32["name"], allow_pickle=False)
            np.testing.assert_array_equal(a_f32, a_u8)

        # Normalized [0, 1] float32 input must continue working cleanly.
        r_norm = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer",
            "job_id": "uwm12-norm",
            "inputs": [{"name": norm_name, "blake3": norm_b3}],
            "params": {"seed": 17, "tap_layers": ["pool"], "pool_tokens": True},
        })
        self.assertAlmostEqual(r_norm["speed_mps"], r_u8["speed_mps"], places=4)

        # infer-edit on UWM-12 <f4 0..=255 clip must also match uint8 bit-for-bit.
        e_u8 = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer-edit",
            "job_id": "uwm12-edit-u8",
            "inputs": [{"name": u8_name, "blake3": u8_b3}],
            "params": {
                "seed": 17,
                "tap_layers": ["pool"],
                "pool_tokens": True,
                "edit": {"tap": "pool", "mode": "erase", "direction": direction.tolist()},
            },
        })
        e_f32 = self.session.handle({
            "schema": "frob.wm.ipc/1",
            "job": "infer-edit",
            "job_id": "uwm12-edit-f32",
            "inputs": [{"name": f32_name, "blake3": f32_b3}],
            "params": {
                "seed": 17,
                "tap_layers": ["pool"],
                "pool_tokens": True,
                "edit": {"tap": "pool", "mode": "erase", "direction": direction.tolist()},
            },
        })
        self.assertEqual(e_f32["speed_mps"], e_u8["speed_mps"])
        self.assertEqual(e_f32["trajectory_xy"], e_u8["trajectory_xy"])

        # Out-of-range and fractional > 1.0 float RGB arrays must refuse with invalid-input.
        bad_cases = [
            ("neg.npy", np.full((4, 32, 32, 3), -1.0, dtype=np.float32)),
            ("over.npy", np.full((4, 32, 32, 3), 256.0, dtype=np.float32)),
            ("frac.npy", np.full((4, 32, 32, 3), 128.5, dtype=np.float32)),
            ("int_over.npy", np.full((4, 32, 32, 3), 300, dtype=np.int32)),
        ]
        for idx, (fname, arr) in enumerate(bad_cases):
            name, b3 = self._save_input(fname, arr)
            job_id = f"bad-rgb-{idx}"
            with self.assertRaises(self.worker.WorkerError) as cm:
                self.session.handle({
                    "schema": "frob.wm.ipc/1",
                    "job": "infer",
                    "job_id": job_id,
                    "inputs": [{"name": name, "blake3": b3}],
                    "params": {"seed": 1, "tap_layers": ["pool"]},
                })
            self.assertEqual(cm.exception.status, "invalid-input")
            self.assertFalse(list(self.scratch.glob(f"{job_id}.*")))
        self._assert_no_hooks()

    def test_bfloat16_edit_hook_preserves_float32_projection_precision(self):
        rng = np.random.default_rng(7)
        direction = rng.normal(size=(1024,)).astype(np.float64)
        u_hat = direction / np.linalg.norm(direction)
        x_bf16 = torch.tensor(rng.normal(size=(1, 8, 1024)), dtype=torch.bfloat16)
        hook = self.worker._make_edit_hook({"mode": "erase", "scale": 1.0, "bias": 0.0}, direction)
        edited = hook(None, None, x_bf16)
        self.assertEqual(edited.dtype, torch.bfloat16)
        proj_after = edited.float().numpy() @ u_hat
        self.assertLess(float(np.max(np.abs(proj_after))), 5e-2)

    @unittest.skipUnless(
        os.environ.get("FROB_TEST_LIVE_BADAS3") == "1",
        "set FROB_TEST_LIVE_BADAS3=1 to run the real 1.04B BADAS 3.0 subprocess IPC test",
    )
    def test_live_1b_badas3_subprocess_ipc_end_to_end(self):
        model_dir = Path(os.environ.get("BADAS3_MODEL", "/Volumes/SANDISK_SSD/scratch/badas3-3.10.0"))
        if not (model_dir / "model.safetensors").is_file():
            self.skipTest(f"BADAS 3.0 weights not staged at {model_dir}")
        x = np.zeros((16, 256, 256, 3), dtype=np.uint8)
        x_name, x_b3 = self._save_input("live_frames.npy", x)
        proc = subprocess.Popen(
            [
                sys.executable,
                str(WORKER),
                "--mode",
                "nexar-hf",
                "--model-dir",
                str(model_dir),
                "--device",
                "auto",
                "--serve",
                "--scratch-dir",
                str(self.scratch),
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        try:
            _send_frame(proc.stdin, {
                "schema": "frob.wm.ipc/1", "job": "describe", "job_id": "live-desc", "inputs": [], "params": {},
            })
            desc_resp = _recv_frame(proc.stdout)
            self.assertEqual(desc_resp["status"], "ok")
            self.assertEqual(desc_resp["description"]["latent_dim"], 1408)
            self.assertEqual(len(desc_resp["description"]["taps"]["read"]), 41)

            _send_frame(proc.stdin, {
                "schema": "frob.wm.ipc/1",
                "job": "infer",
                "job_id": "live-inf-1",
                "inputs": [{"name": x_name, "blake3": x_b3}],
                "params": {"seed": 42, "tap_layers": ["encoder.layer.0", "encoder.layer.39", "pool"], "pool_tokens": True},
            })
            inf_resp = _recv_frame(proc.stdout)
            self.assertEqual(inf_resp["status"], "ok", f"live infer error: {inf_resp}")
            self.assertEqual(inf_resp["model_mode"], "badas3")
            self.assertEqual(len(inf_resp["trajectory_xy"]), 6)
            self.assertEqual(len(inf_resp["trajectory_xy"][0]), 64)
            self.assertEqual(len(inf_resp["pose_xy"]), 20)
            self.assertEqual(len(inf_resp["outputs"]), 3)
            for out_entry in inf_resp["outputs"]:
                arr = np.load(self.scratch / out_entry["name"], allow_pickle=False)
                self.assertEqual(arr.shape, (1, 1408))

            _send_frame(proc.stdin, {
                "schema": "frob.wm.ipc/1", "job": "infer", "job_id": "live-robot",
                "inputs": [{"name": x_name, "blake3": x_b3}],
                "params": {"seed": 42, "sensor_speed_mps": 0.375},
            })
            sensor = _recv_frame(proc.stdout)
            self.assertEqual(sensor["status"], "ok", sensor.get("error"))
            self.assertEqual((inf_resp["speed_source"], sensor["speed_source"]), ("head", "sensor"))
            self.assertEqual(sensor["speed_mps"], 0.375)
            self.assertEqual(sensor["speed_head_mps"], inf_resp["speed_mps"])
            controls = np.array(sensor["trajectory_controls"])
            self.assertEqual(controls.shape, (6, 64, 2))
            self.assertTrue(np.isfinite(controls).all())
            self.assertEqual(sensor["trajectory_controls"], inf_resp["trajectory_controls"])
            self.assertNotEqual(sensor["trajectory_xy"], inf_resp["trajectory_xy"])
            self.assertEqual(sensor["trajectory_best_xy"], sensor["trajectory_xy"][sensor["trajectory_best_mode"]])

            _send_frame(proc.stdin, {
                "schema": "frob.wm.ipc/1", "job": "shutdown", "job_id": "live-stop", "inputs": [], "params": {},
            })
            stop_resp = _recv_frame(proc.stdout)
            self.assertEqual(stop_resp["status"], "ok")
            proc.wait(timeout=30)
            self.assertEqual(proc.returncode, 0)
        finally:
            for pipe in (proc.stdin, proc.stdout, proc.stderr):
                if pipe is not None:
                    pipe.close()
            if proc.poll() is None:
                proc.kill()
                proc.wait()


if __name__ == "__main__":
    unittest.main()

import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from argparse import Namespace
from pathlib import Path

try:
    import numpy as np
except ImportError:
    np = None

if np is not None:
    from scripts.workers import nexar_wm_paired_replay as pair


@unittest.skipIf(np is None, "NumPy is required for RGB recordings")
class PairedInputs(unittest.TestCase):
    """Generated inputs exercise admission and an optional offline model control."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.rgb = self.root / "rgb.npy"
        np.save(self.rgb, np.zeros((16, 4, 6, 3), dtype=np.uint8))
        self.exposures = [
            {"time_s": i / 8, "world_from_body": [i / 8, 0, 0, 0, 0, 0, 1], "speed_mps": 1} for i in range(16)
        ]
        self.doc = {
            "capture_id": "fixture-a",
            "source": "simulation-camera",
            "speed_source": "simulator-odometry",
            "world_frame": "survey",
            "body_frame": "base",
            "camera": {
                "height": 4,
                "width": 6,
                "intrinsics": [3, 3, 3, 2],
                "body_from_camera": [0, 0, 1, 0, 0, 0, 1],
            },
            "rgb": {"path": "rgb.npy", "sha256": hashlib.sha256(self.rgb.read_bytes()).hexdigest()},
            "exposures": self.exposures,
        }

    def load(self, doc):
        path = self.root / (doc["capture_id"] + ".json")
        path.write_text(json.dumps(doc))
        return pair.read_record(path, doc["source"])

    def replay_doc(self, ref):
        return {
            **self.doc,
            "capture_id": "fixture-b",
            "source": "simulation-replay",
            "replay_of_sha256": ref.digest,
        }

    def test_render_identity_control_and_quaternion_sign(self):
        ref = self.load(self.doc)
        replay = self.replay_doc(ref)
        replay["camera"] = {**replay["camera"], "body_from_camera": [0, 0, 1, 0, 0, 0, -1]}
        self.assertEqual(set(pair.match(ref, self.load(replay), True)["worst_difference"].values()), {0})

    def test_must_identify_exact_independent_physical_capture(self):
        ref = self.load(self.doc)
        with self.assertRaisesRegex(pair.PairError, "physical-camera"):
            pair.read_record(self.root / "fixture-a.json", "physical-camera")
        replay = self.replay_doc(ref)
        with self.assertRaisesRegex(pair.PairError, "independent"):
            pair.match(ref, self.load(replay), False)
        replay["replay_of_sha256"] = "not-the-capture"
        with self.assertRaisesRegex(pair.PairError, "exact reference"):
            pair.match(ref, self.load(replay), True)

    def two_windows(self, doc, pixels):
        path = self.root / (doc["capture_id"] + ".npy")
        np.save(path, pixels)
        return self.load(
            {
                **doc,
                "rgb": {"path": path.name, "sha256": hashlib.sha256(path.read_bytes()).hexdigest()},
                "exposures": [
                    {**self.exposures[i % 16], "time_s": i / 8, "speed_mps": 1 + i // 16} for i in range(32)
                ],
            }
        )

    def test_independence_is_checked_for_each_scored_window_before_model_startup(self):
        # Generated RGB only. Exercise physical-mode admission without weights.
        images = np.arange(32 * 4 * 6 * 3, dtype=np.uint8).reshape(32, 4, 6, 3)
        ref = self.two_windows(
            {**self.doc, "source": "physical-camera", "speed_source": "robot-odometry"}, images
        )
        for copied in (0, 16, None):
            pixels = images ^ 1
            if copied is not None:
                pixels[copied : copied + 16] = images[copied : copied + 16]
            replay = self.two_windows(self.replay_doc(ref), pixels)
            if copied is None:
                self.assertEqual(pair.match(ref, replay, False)["worst_difference"]["time_s"], 0)
                continue
            with self.subTest(copied=copied):
                run = subprocess.run(
                    [
                        sys.executable,
                        "-B",
                        pair.__file__,
                        "--real",
                        self.root / "fixture-a.json",
                        "--replay",
                        self.root / "fixture-b.json",
                        "--scratch-dir",
                        self.root,
                        "--model-dir",
                        self.root / "no-weights",
                    ],
                    capture_output=True,
                    text=True,
                    timeout=15,
                    check=False,
                )
                self.assertEqual(run.returncode, 1)
                self.assertEqual(run.stdout, "")
                self.assertIn(f"paired replay refused: byte-identical window at frame {copied} ", run.stderr)
                self.assertNotIn("Traceback", run.stderr)

    def test_badas3_device_is_pinned_to_the_loaded_model(self):
        for requested, actual in [("cpu", "cpu"), ("mps", "mps:0"), ("cuda", "cuda:2")]:
            description = {"model_type": "badas3", "device": actual}
            self.assertEqual(pair.replay_device(description, requested), actual)
            pair.check_inference_device({"model_mode": "badas3", "device": actual}, actual)
        for description in [
            {"model_type": "badas3"},
            {"model_type": "badas3", "device": "cpu"},
            {"model_type": "badas3", "device": "cuda:invalid"},
            {"model_type": "other", "device": "cuda:0"},
        ]:
            with self.subTest(description=description), self.assertRaises(pair.PairError):
                pair.replay_device(description, "cuda")
        for response in [
            {"model_mode": "badas3", "device": "cuda:1"},
            {"model_mode": "badas3"},
            {"model_mode": "synthetic", "device": "cuda:0"},
        ]:
            with self.subTest(response=response), self.assertRaises(pair.PairError):
                pair.check_inference_device(response, "cuda:0")

    def test_simulated_identity_through_tiny_checkpoint_and_worker(self):
        from scripts.workers.tests.test_nexar_wm_badas3 import (
            BADAS3Model,
            _tiny_badas3_config,
            torch,
        )

        if BADAS3Model is None:
            self.skipTest("optional BADAS3 and PyTorch packages required")

        # Keep the replay adapter's real 16-frame / 64-control contract while
        # reducing only the network size. No released weights or real footage.
        config = _tiny_badas3_config()
        config.num_frames = config.backbone["frames_per_clip"] = 16
        config.token_grid = (8, 2, 2)
        config.trajectory["horizon_steps"] = 64
        checkpoint = self.root / "tiny"
        with torch.random.fork_rng(devices=[]):
            torch.manual_seed(777)
            BADAS3Model(config).eval().save_pretrained(checkpoint)
        pixels = np.zeros((32, 4, 6, 3), dtype=np.uint8)
        ref = self.two_windows(self.doc, pixels)
        pixels[16:] = 255
        replay = self.two_windows(self.replay_doc(ref), pixels)
        report = pair.evaluate(
            Namespace(
                real=self.root / "fixture-a.json",
                replay=self.root / "fixture-b.json",
                render_reference=True,
                model_dir=checkpoint,
                scratch_dir=self.root,
                device="cpu",
                tap="encoder.layer.1",
            )
        )
        self.assertEqual(report["comparison"], "simulation-control")
        self.assertEqual(report["qualification"], "descriptive-only")
        self.assertEqual(report["device"], "cpu")
        self.assertEqual(report["reference_sha256"], ref.digest)
        self.assertEqual(report["replay_sha256"], replay.digest)
        self.assertEqual(len(report["windows"]), 2)
        window, changed = report["windows"]
        self.assertEqual(window["end_time_s"], 15 / 8)
        self.assertEqual(window["sensor_speed_mps"], 1)
        self.assertEqual(window["reference"], window["replay"])
        self.assertTrue(window["mode_agreement"])
        self.assertAlmostEqual(window["latent_cosine"], 1.0, places=5)
        self.assertEqual(window["latent_l2"], 0.0)
        self.assertEqual(window["selected_accel_mae_mps2"], 0.0)
        self.assertEqual(window["selected_curvature_mae_inv_m"], 0.0)
        self.assertEqual(changed["end_time_s"], 31 / 8)
        self.assertEqual(changed["sensor_speed_mps"], 2)
        self.assertGreater(changed["latent_l2"], 0.0)
        self.assertNotEqual(changed["reference"]["latent_blake3"], changed["replay"]["latent_blake3"])

    def test_articulated_camera_records_every_exposure(self):
        moving = {**self.doc, "camera": dict(self.doc["camera"])}
        del moving["camera"]["body_from_camera"]
        moving["exposures"] = [
            {**e, "body_from_camera": [0, e["time_s"] / 10, 1, 0, 0, 0, 1]} for e in self.exposures
        ]
        ref = self.load(moving)
        replay = {
            **moving,
            "capture_id": "fixture-b",
            "source": "simulation-replay",
            "replay_of_sha256": ref.digest,
        }
        self.assertEqual(pair.match(ref, self.load(replay), True)["worst_difference"]["mount_m"], 0)
        replay["exposures"] = [*moving["exposures"][:-1], self.exposures[-1]]
        with self.assertRaisesRegex(pair.PairError, "missing camera mount"):
            self.load(replay)
        replay["exposures"][-1] = {**self.exposures[-1], "body_from_camera": [0, 0, 1, 0, 0, 0, 1]}
        with self.assertRaisesRegex(pair.PairError, "mount_m"):
            pair.match(ref, self.load(replay), True)

    def test_v1_planar_recording_refuses_without_calibration(self):
        path = self.root / "robot-eye.jsonl"
        path.write_text(json.dumps({"schema": "frankenrobotics.kitchen.eye-trajectory.v1"}))
        with self.assertRaisesRegex(pair.PairError, "per-exposure SE\\(3\\)"):
            pair.read_record(path, "simulation-camera")

    def test_missing_inputs_speed_and_temporal_gaps(self):
        for key in ("camera", "rgb", "exposures"):
            with self.subTest(key=key), self.assertRaises(KeyError):
                self.load({k: v for k, v in self.doc.items() if k != key})
        with self.assertRaisesRegex(pair.PairError, "measured"):
            self.load({**self.doc, "speed_source": "world-model"})
        for field, bad in (("speed_mps", -0.2), ("time_s", 0.7), ("world_from_body", [0] * 7)):
            with self.subTest(field=field), self.assertRaises(pair.PairError):
                self.load({**self.doc, "exposures": [{**self.exposures[0], field: bad}, *self.exposures[1:]]})

    def test_camera_clock_chassis_and_odometry_all_constrain_admission(self):
        ref = self.load(self.doc)
        replay = self.replay_doc(ref)
        for field, update in (
            ("coordinate", {"world_frame": "different-survey"}),
            ("mount_m", {"camera": {**self.doc["camera"], "body_from_camera": [0.01, 0, 1, 0, 0, 0, 1]}}),
            ("intrinsics", {"camera": {**self.doc["camera"], "intrinsics": [4, 3, 3, 2]}}),
            ("time_s", {"exposures": [{**e, "time_s": e["time_s"] + 0.1} for e in self.exposures]}),
            ("speed_mps", {"exposures": [{**e, "speed_mps": 0.5} for e in self.exposures]}),
            (
                "chassis_m",
                {"exposures": [{**e, "world_from_body": [0, 0, 0, 0, 0, 0, 1]} for e in self.exposures]},
            ),
        ):
            with self.subTest(field=field), self.assertRaisesRegex(pair.PairError, field):
                pair.match(ref, self.load({**replay, **update}), True)

    def test_requires_actual_rgb_file_and_matching_shape_digest(self):
        with self.assertRaisesRegex(pair.PairError, "digest"):
            self.load({**self.doc, "rgb": {"path": "rgb.npy", "sha256": "0" * 64}})
        with self.assertRaisesRegex(pair.PairError, "RGB must"):
            self.load({**self.doc, "camera": {**self.doc["camera"], "width": 7}})

    def test_rgb_path_rejects_absolute_traversal_and_symlinks(self):
        outside = tempfile.TemporaryDirectory()
        self.addCleanup(outside.cleanup)
        outside_dir = Path(outside.name)
        outside_rgb = outside_dir / "outside.npy"
        np.save(outside_rgb, np.zeros((16, 4, 6, 3), dtype=np.uint8))
        outside_sha = hashlib.sha256(outside_rgb.read_bytes()).hexdigest()

        # Absolute path outside the recording directory
        with self.assertRaisesRegex(pair.PairError, "relative"):
            self.load({**self.doc, "rgb": {"path": str(outside_rgb), "sha256": outside_sha}})

        # Parent-directory traversal escaping the recording directory
        sub = self.root / "nested"
        sub.mkdir()
        nested_manifest = sub / "nested.json"
        nested_doc = {
            **self.doc,
            "rgb": {"path": "../rgb.npy", "sha256": self.doc["rgb"]["sha256"]},
        }
        nested_manifest.write_text(json.dumps(nested_doc))
        with self.assertRaisesRegex(pair.PairError, "escape"):
            pair.read_record(nested_manifest, nested_doc["source"])

        # Symlink leaf pointing outside
        link_leaf = self.root / "link.npy"
        link_leaf.symlink_to(outside_rgb)
        with self.assertRaisesRegex(pair.PairError, "symlink"):
            self.load({**self.doc, "rgb": {"path": "link.npy", "sha256": outside_sha}})

        # Symlink intermediate directory pointing outside
        link_dir = self.root / "sublink"
        link_dir.symlink_to(outside_dir, target_is_directory=True)
        with self.assertRaisesRegex(pair.PairError, "symlink"):
            self.load({**self.doc, "rgb": {"path": "sublink/outside.npy", "sha256": outside_sha}})

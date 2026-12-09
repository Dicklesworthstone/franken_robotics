"""Offline BADAS3 capture with a locally generated tiny checkpoint and synthetic windows."""

import json
from pathlib import Path
import sys
import tempfile
import unittest

WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))

try:
    import numpy as np
except ImportError:
    np = None

if np is not None:
    import nexar_wm_capture as capture
    from nexar_wm_interventions import ExperimentError, _validate_frames

from test_nexar_wm_badas3 import BADAS3Model, _tiny_badas3_config, torch


@unittest.skipIf(np is None, "NumPy is required for frame preflight")
class Badas3FrameContractTests(unittest.TestCase):
    def test_raw_and_prepared_layouts_and_numeric_bounds(self):
        description = {
            "model_type": "badas3", "head_sidecars": True,
            "input": {"num_frames": 4, "fps_num": 8, "fps_den": 1, "frame_stride": 1,
                      "width": 32, "height": 32, "resize": "squash_area", "rank": 5, "dtype": "<f4"},
        }
        raw = np.full((4, 12, 18, 3), 128, dtype=np.float32)
        prepared = np.full((1, 3, 4, 32, 32), -2.25, dtype=np.float32)
        for label, window in (
            ("THWC integer pixels", raw), ("THWC normalized pixels", raw / 255),
            ("BCTHW", prepared), ("BTCHW", prepared.swapaxes(1, 2)), ("CTHW", prepared[0]),
        ):
            with self.subTest(label=label):
                _validate_frames(window, description, np)
        for label, window in (
            ("wrong channel count", prepared[:, :2]), ("wrong window length", raw[:3]),
            ("fractional byte pixel", raw + 0.5), ("outside byte range", raw * 2),
            ("prepared float32 overflow", np.full(prepared.shape, np.finfo(np.float64).max)),
        ):
            with self.subTest(label=label), self.assertRaises(ExperimentError):
                _validate_frames(window, description, np)


@unittest.skipIf(BADAS3Model is None, "optional BADAS3, NumPy and Torch packages are required")
class Badas3CheckpointCaptureTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from badas3 import BADAS3VideoProcessor

        tmp = tempfile.TemporaryDirectory(prefix="frob-capture-badas3-checkpoint-")
        cls.addClassCleanup(tmp.cleanup)
        cls.checkpoint = Path(tmp.name) / "checkpoint"
        config = _tiny_badas3_config()
        with torch.random.fork_rng(devices=[]):
            torch.manual_seed(777)
            BADAS3Model(config).eval().save_pretrained(cls.checkpoint)
        cls.processor = BADAS3VideoProcessor(config=config)

    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="frob-capture-badas3-")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.out = self.root / "captured"

    def capture_windows(self, *, invalid_last=False):
        rng = np.random.default_rng(79)
        clips = rng.integers(0, 256, size=(4, 4, 24, 40, 3), dtype=np.uint8)
        prepared = self.processor(clips[0], return_tensors="pt")["pixel_values_videos"].numpy()
        self.assertEqual(prepared.shape, (1, 3, 4, 32, 32))
        windows = [clips[0].astype("<f4"), np.ascontiguousarray(prepared, dtype="<f4")]
        windows.extend(clip.astype("<f4") for clip in clips[1:])
        if invalid_last:
            windows[-1][0, 0, 0, 0] = 42.5

        # Rows 0 and 1 intentionally encode the same training window. The
        # held-out group uses independently generated pixels from the fixture.
        groups = ["train-a", "train-a", "train-b", "train-b", "heldout-a"]
        cases = []
        for index, (group, window) in enumerate(zip(groups, windows, strict=True)):
            path = self.root / f"window-{index}.npy"
            np.save(path, window, allow_pickle=False)
            cases.append({
                "name": f"clip-{index}", "group_id": group, "target": int(index > 1),
                "frames": {"path": path.name, "blake3": capture.hash_bytes(path.read_bytes())},
            })
        manifest = self.root / "inputs.json"
        manifest.write_text(json.dumps({
            "schema": capture.INPUT_SCHEMA, "tap": "encoder.layer.1", "cases": cases,
            "split": {"train": ["train-a", "train-b"], "heldout": ["heldout-a"]},
        }), encoding="utf-8")
        return capture.capture_dataset(
            manifest=manifest, model_dir=self.checkpoint, out_dir=self.out,
            mark="synthetic", device="cpu", seed=42, wall_time_s=90,
        )

    def test_raw_rgb_and_prepared_checkpoint_captures_match(self):
        report = self.capture_windows()
        self.assertEqual(report, json.loads((self.out / "capture.json").read_text()))
        self.assertEqual(report["split"]["train_rows"], [0, 1, 2, 3])
        self.assertEqual(report["split"]["heldout_rows"], [4])
        self.assertEqual(report["description"]["model_type"], "badas3")
        expected_heads = {
            "speed_mps": (1,), "risk_prob": (1,), "pose_xy": (6, 2), "trajectory_xy": (6, 8, 2),
        }
        pooled = np.load(self.out / "latents.npy", allow_pickle=False)
        self.assertEqual(pooled.shape, (5, 64))
        names = set()
        for index, row in enumerate(report["rows"]):
            self.assertEqual(set(row["heads"]), set(expected_heads))
            outputs = [(row["tap"], (1, 8, 64))]
            for name, shape in expected_heads.items():
                head = row["heads"][name]
                self.assertEqual(head["shape"], list(shape))
                outputs.append((head["output"], shape))
            for descriptor, shape in outputs:
                path = self.out / descriptor["name"]
                data = path.read_bytes()
                inventory = report["artifacts"][descriptor["name"]]
                self.assertEqual(descriptor["bytes"], len(data))
                self.assertEqual(descriptor["blake3"], capture.hash_bytes(data))
                self.assertEqual(inventory["blake3"], descriptor["blake3"])
                self.assertNotIn(descriptor["name"], names)
                names.add(descriptor["name"])
                array = np.load(path, allow_pickle=False)
                self.assertEqual(array.shape, shape)
                self.assertTrue(np.isfinite(array).all())
            tap = np.load(self.out / row["tap"]["name"], allow_pickle=False)
            np.testing.assert_array_equal(pooled[index], tap.mean(axis=(0, 1), dtype=np.float64))
        self.assertEqual(len(names), 25)
        raw, prepared = report["rows"][:2]
        np.testing.assert_array_equal(pooled[0], pooled[1])
        self.assertEqual(raw["tap"]["blake3"], prepared["tap"]["blake3"])
        for name in expected_heads:
            raw_file = self.out / raw["heads"][name]["output"]["name"]
            prepared_file = self.out / prepared["heads"][name]["output"]["name"]
            self.assertEqual(raw_file.read_bytes(), prepared_file.read_bytes())

    def test_invalid_last_rgb_window_prevents_all_inference_outputs(self):
        with self.assertRaisesRegex(capture.CaptureError, "RGB|pixel|integer"):
            self.capture_windows(invalid_last=True)
        # The staged input snapshots are permitted. A tap or head from an
        # earlier valid window would show that preflight ran too late.
        self.assertEqual(list((self.out / "worker").glob("capture_*.npy")), [])
        for name in ("latents.npy", "targets.npy", "fit-inputs.json", "capture.json"):
            self.assertFalse((self.out / name).exists(), name)


if __name__ == "__main__":
    unittest.main()

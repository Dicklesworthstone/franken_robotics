"""Token erasure diagnostics through real, offline checkpoint inference.

The saved float32 checkpoint and production worker are used without replacing
loaders, hooks or responses. This synthetic integration fixture is deliberately
not evidence about any released Nexar model or a complete causal-use verdict.
"""

import importlib
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import textwrap
import unittest
from unittest.mock import patch

import test_nexar_wm_interventions_checkpoint as checkpoint_fixture


WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))


@unittest.skipIf(
    checkpoint_fixture.MISSING_DEPS,
    "optional dependencies unavailable: " + ", ".join(checkpoint_fixture.MISSING_DEPS),
)
class CheckpointDiagnosticsTests(unittest.TestCase):
    def setUp(self):
        import numpy as np
        import torch

        self.np = np
        old_threads, old_rng = torch.get_num_threads(), torch.get_rng_state()
        torch.set_num_threads(1)
        self.addCleanup(torch.set_num_threads, old_threads)
        self.addCleanup(torch.set_rng_state, old_rng)
        temporary = tempfile.TemporaryDirectory(prefix="frob-checkpoint-diagnostics-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.checkpoint = self.root / "checkpoint"
        self.checkpoint.mkdir()
        (self.checkpoint / "__init__.py").write_text("", encoding="utf-8")
        config = checkpoint_fixture.CONFIG_SOURCE
        self.assertIn('"shape": [1, 2]', config)
        self.assertIn('"outputs": {"tap":', config)
        config = config.replace('"shape": [1, 2]', '"shape": [2, 2]')
        config = config.replace('"outputs": {"tap":', '"invocations": {"tap": 0},\n            "outputs": {"tap":')
        (self.checkpoint / "configuration_frob_checkpoint.py").write_text(
            textwrap.dedent(config), encoding="utf-8",
        )
        (self.checkpoint / "modeling_frob_checkpoint.py").write_text(
            textwrap.dedent(checkpoint_fixture.MODEL_SOURCE), encoding="utf-8",
        )
        package_name = "frob_diagnostics_fixture_" + format(id(self), "x")
        spec = importlib.util.spec_from_file_location(
            package_name, self.checkpoint / "__init__.py",
            submodule_search_locations=[str(self.checkpoint)],
        )
        package = importlib.util.module_from_spec(spec)
        sys.modules[package_name] = package

        def forget_fixture_modules():
            for name in list(sys.modules):
                if name == package_name or name.startswith(package_name + "."):
                    sys.modules.pop(name, None)

        self.addCleanup(forget_fixture_modules)
        spec.loader.exec_module(package)
        fixture = importlib.import_module(package_name + ".modeling_frob_checkpoint")
        model = fixture.FrobCheckpointModel(fixture.FrobCheckpointConfig())
        with torch.no_grad():
            model.encoder.weight.copy_(torch.eye(2, dtype=torch.float32))
        model.save_pretrained(self.checkpoint, safe_serialization=True)
        self.assertTrue((self.checkpoint / "model.safetensors").is_file())
        del model
        (self.checkpoint / "model_license.toml").write_text(
            'license_id = "Synthetic-Test-Only"\n', encoding="utf-8",
        )
        self.enterContext(patch.dict(os.environ, {
            "HF_HUB_OFFLINE": "1", "TRANSFORMERS_OFFLINE": "1",
            "HF_HUB_DISABLE_TELEMETRY": "1",
            "HF_HOME": str(self.root / "hf-home"),
            "HF_HUB_CACHE": str(self.root / "hf-home" / "hub"),
            "HF_MODULES_CACHE": str(self.root / "hf-modules"),
            "XDG_CACHE_HOME": str(self.root / "cache"),
            "CUDA_VISIBLE_DEVICES": "", "TOKENIZERS_PARALLELISM": "false",
            "OMP_NUM_THREADS": "1", "MKL_NUM_THREADS": "1", "OPENBLAS_NUM_THREADS": "1",
        }))

    def test_pooled_pass_cannot_hide_token_residual_after_real_checkpoint_erasure(self):
        import nexar_wm_analysis as analysis
        import nexar_wm_capture as capturing
        import nexar_wm_fit as fitting
        import nexar_wm_interventions as interventions

        np = self.np
        train = [(-2., -.25), (2., -.25), (-2., .25), (2., .25)]
        heldout = [(speed, nuisance) for speed in (-3., -2., -1., 1., 2., 3.)
                   for nuisance in (-1 / 64, 1 / 64)]
        train_groups = ["train-a", "train-b", "train-c", "train-d"]
        heldout_groups = [f"heldout-{index:02d}" for index in range(len(heldout))]
        selection = {"output_path": ["hidden_states", 1, "latent"], "invocation": 0}
        manifest = {
            "schema": capturing.INPUT_SCHEMA, "tap": "tap", "tap_selection": selection,
            "model_weight_id": capturing.hash_bytes((self.checkpoint / "model.safetensors").read_bytes()),
            "split": {"train": train_groups, "heldout": heldout_groups}, "cases": [],
        }
        for index, ((speed, nuisance), group) in enumerate(zip(
            train + heldout, train_groups + heldout_groups, strict=True,
        )):
            path = self.root / f"frames-{index}.npy"
            # Pooling cancels the second coordinate's speed signal. Erasing
            # the first coordinate leaves it available at each token position.
            tokens = [[speed, speed + nuisance], [speed, -speed + nuisance]]
            np.save(path, np.asarray(tokens, dtype="<f4"), allow_pickle=False)
            manifest["cases"].append({
                "name": f"window-{index}", "group_id": group, "target": speed,
                "frames": {"path": path.name, "blake3": capturing.hash_bytes(path.read_bytes())},
            })
        manifest_path = self.root / "capture-inputs.json"
        manifest_path.write_text(json.dumps(manifest, allow_nan=False), encoding="utf-8")
        capture_dir, fit_dir, campaign_dir = [self.root / name for name in ("capture", "fit", "campaign")]
        captured = capturing.capture_dataset(
            manifest=manifest_path, model_dir=self.checkpoint, out_dir=capture_dir,
            mark="synthetic", seed=17, wall_time_s=120,
        )
        fitting.prepare_factors(
            manifest=capture_dir / "fit-inputs.json", out_dir=fit_dir,
            mark="synthetic", ridge_alpha=0., random_controls=2, seed=5,
        )
        campaign = interventions.run_fitted_campaign(
            fit_bundle=fit_dir / "fit.json", model_dir=self.checkpoint, out_dir=campaign_dir,
            cases=[{
                "name": f"evaluation-{index}", "group_id": row["group_id"],
                "frames_npy": capture_dir / row["frames"]["name"],
            } for index, row in enumerate(captured["rows"][4:])],
            mark="synthetic", seed=17, alphas=(0., 1.), wall_time_s=180,
        )
        for case in campaign["cases"]:
            self.assertEqual(case["baseline"]["model_mode"], "nexar-hf")
            self.assertEqual(case["baseline"]["initialization"], {"mode": "pretrained"})
            for arm in [case, *case["control_arms"]]:
                self.assertTrue(arm["controls"]["zero_edit"]["bit_identical"])
                self.assertTrue(arm["controls"]["self_anchor"]["allclose"])
        report = analysis.analyze_campaign(
            capture=capture_dir / "capture.json", fit_bundle=fit_dir / "fit.json",
            campaign=campaign_dir / "report.json", out_dir=self.root / "analysis",
            mark="synthetic", alpha=1., effect_floor=1e-12, reprobe_ridge_alpha=0.,
            # This whole-group derangement maps training labels to -8*nuisance.
            # Its heldout predictions are nearly zero and cannot reconstruct speed.
            reprobe_shuffle_groups={
                "train-a": "train-b", "train-b": "train-d",
                "train-c": "train-a", "train-d": "train-c",
            },
            token_sample_size=2, token_seed=31, activation_atol=1e-6, activation_rtol=1e-6,
            manifold_covariance_ridge=.01, wall_time_s=180,
        )
        self.assertEqual(json.loads((self.root / "analysis" / "analysis.json").read_text()), report)
        self.assertTrue(report["checks"]["edited_checkpoint_taps_verified"])
        pooled = report["pooled_reprobe"]
        self.assertTrue(pooled["edited_checkpoint_taps_verified"])
        self.assertAlmostEqual(pooled["baseline"]["targets"][0]["r2"], 1.)
        self.assertAlmostEqual(pooled["erased"]["targets"][0]["r2"], 0.)
        self.assertAlmostEqual(pooled["null"]["targets"][0]["r2"], -3 / 896, places=10)
        self.assertTrue(pooled["checks"][0]["passed"])
        token = report["token_reprobe"]
        self.assertTrue(token["edited_checkpoint_taps_verified"])
        self.assertEqual(token["selection"]["positions"], [0, 1])
        self.assertEqual(token["status"], "token-level-residual")
        self.assertFalse(token["sampled_erasure_passed"])
        for position in token["positions"]:
            self.assertGreater(position["erased"]["targets"][0]["r2"], .99)
            self.assertTrue(position["checks"][0]["null_control_passed"])
            self.assertFalse(position["checks"][0]["passed"])
        manifold = report["manifold"]
        self.assertEqual(manifold["sample_counts"], {"natural_heldout": 12, "edited_heldout": 36})
        self.assertEqual(manifold["calibration"]["capture_rows"], list(range(4, 16)))
        np.testing.assert_allclose(manifold["fit"]["mean"], [0., 0.])
        self.assertEqual(len(manifold["arms"]), 3)
        self.assertEqual(len(manifold["common_subset"]["case_mask"]), 12)
        for head in report["heads"].values():
            self.assertIn("in_domain_comparison", head)
        self.assertFalse(report["checks"]["token_level_erasure_verified"])
        self.assertFalse(any(report["authorization"].values()))
        self.assertIsNone(report["causal_use_verdict"])


if __name__ == "__main__":
    unittest.main()

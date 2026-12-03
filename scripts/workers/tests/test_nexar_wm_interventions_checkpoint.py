"""End-to-end intervention measurements through an actual offline checkpoint.

These tests author a tiny nonlinear Hugging Face checkpoint, save real weights,
and launch the shipped experiment CLI and worker. No loader, client, or forward
method is substituted. The fixture proves integration and measured effects; it
does not stand in for validation of a released Nexar checkpoint.
"""

import importlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import textwrap
import unittest

from test_nexar_wm_checkpoint import CONFIG_SOURCE, MISSING_DEPS
import test_nexar_wm_worker as protocol


RUNNER = Path(__file__).resolve().parents[1] / "nexar_wm_interventions.py"

MODEL_SOURCE = """\
from dataclasses import dataclass
import torch
from transformers import PreTrainedModel
from transformers.utils import ModelOutput
from .configuration_frob_checkpoint import FrobCheckpointConfig


@dataclass
class TapOutput(ModelOutput):
    hidden_states: tuple = None
    auxiliary: torch.Tensor = None


@dataclass
class PredictionOutput(ModelOutput):
    auxiliary: torch.Tensor = None
    predictions: dict = None


class StructuredTap(torch.nn.Module):
    def forward(self, hidden):
        return TapOutput(
            hidden_states=(["unchanged"], {"latent": hidden, "metadata": "retained"}),
            auxiliary=torch.ones_like(hidden),
        )


class FrobCheckpointModel(PreTrainedModel):
    config_class = FrobCheckpointConfig
    base_model_prefix = "frob_checkpoint"
    main_input_name = "frames"

    def __init__(self, config):
        super().__init__(config)
        self.encoder = torch.nn.Linear(2, 2, bias=False, dtype=torch.float32)
        self.tap = StructuredTap()
        self.forward_calls = 0
        self.post_init()

    def _init_weights(self, module):
        if isinstance(module, torch.nn.Linear):
            torch.nn.init.uniform_(module.weight, -0.5, 0.5)

    def forward(self, frames):
        self.forward_calls += 1
        tapped = self.tap(self.encoder(frames))
        assert isinstance(tapped, TapOutput)
        assert tapped.hidden_states is tapped["hidden_states"]
        assert tapped.hidden_states[0] == ["unchanged"]
        assert tapped.hidden_states[1]["metadata"] == "retained"
        hidden = tapped.hidden_states[1]["latent"]
        center = hidden.mean(dim=0)
        speed = center[0]
        if getattr(self.config, "plant_stateful", False):
            speed = speed + self.forward_calls * 0.125
        # The second latent coordinate is deliberately unused. The nonlinear
        # path head distinguishes real downstream inference from a linear proxy.
        path = torch.stack((torch.stack((speed, speed * speed)),
                            torch.stack((2 * speed, speed * speed * speed))))
        return PredictionOutput(auxiliary=center, predictions={
            "motion": (speed, path), "risk": speed / 10.0,
        })
"""


@unittest.skipIf(MISSING_DEPS, "optional dependencies unavailable: " + ", ".join(MISSING_DEPS))
class CheckpointInterventionTests(unittest.TestCase):
    def setUp(self):
        import numpy as np
        import torch

        self.np = np
        old_threads, old_rng = torch.get_num_threads(), torch.get_rng_state()
        torch.set_num_threads(1)
        self.addCleanup(torch.set_num_threads, old_threads)
        self.addCleanup(torch.set_rng_state, old_rng)
        temp = tempfile.TemporaryDirectory(prefix="frob-hf-intervention-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.checkpoint = self.root / "checkpoint"
        self.checkpoint.mkdir()
        (self.checkpoint / "__init__.py").write_text("", encoding="utf-8")
        (self.checkpoint / "configuration_frob_checkpoint.py").write_text(
            textwrap.dedent(CONFIG_SOURCE), encoding="utf-8",
        )
        (self.checkpoint / "modeling_frob_checkpoint.py").write_text(
            textwrap.dedent(MODEL_SOURCE), encoding="utf-8",
        )
        package_name = "frob_intervention_fixture_" + format(id(self), "x")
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
        self.stage("frames", [1.0, 0.0], (1, 2))
        self.stage("source", [3.0, 0.0], (1, 2))
        self.stage("u", [1.0, 0.0], (2, 1))
        self.stage("v", [1.0, 0.0], (2, 1))
        self.environment = dict(os.environ)
        self.environment.update({
            "HF_HUB_OFFLINE": "1", "TRANSFORMERS_OFFLINE": "1",
            "HF_HUB_DISABLE_TELEMETRY": "1",
            "HF_HOME": str(self.root / "hf-home"),
            "HF_HUB_CACHE": str(self.root / "hf-home" / "hub"),
            "HF_MODULES_CACHE": str(self.root / "hf-modules"),
            "XDG_CACHE_HOME": str(self.root / "cache"),
            "CUDA_VISIBLE_DEVICES": "", "TOKENIZERS_PARALLELISM": "false",
            "OMP_NUM_THREADS": "1", "MKL_NUM_THREADS": "1", "OPENBLAS_NUM_THREADS": "1",
        })

    def stage(self, name, values, shape):
        (self.root / (name + ".npy")).write_bytes(protocol.npy_bytes(values, shape))

    def run_cli(self, name):
        out_dir = self.root / name
        result = subprocess.run(
            [
                sys.executable, str(RUNNER), "--model-dir", str(self.checkpoint),
                "--frames-npy", str(self.root / "frames.npy"),
                "--source-frames-npy", str(self.root / "source.npy"),
                "--u", str(self.root / "u.npy"), "--v", str(self.root / "v.npy"),
                "--tap", "tap", "--read-tap", "encoder", "--out-dir", str(out_dir),
                "--mark", "synthetic", "--alphas", "0,0.5,1",
                "--seed", "18446744073709551615", "--device", "cpu", "--timeout-s", "45",
                "--output-quota-bytes", "1048576",
            ],
            cwd=self.root, env=self.environment, capture_output=True, text=True, timeout=90,
        )
        return result, out_dir

    def read_array(self, out_dir, descriptor):
        payload = (out_dir / descriptor["name"]).read_bytes()
        self.assertEqual(protocol.BLAKE3.hash_hex(payload), descriptor["blake3"])
        if "bytes" in descriptor:
            self.assertEqual(len(payload), descriptor["bytes"])
        return self.np.load(out_dir / descriptor["name"], allow_pickle=False)

    def successful_run(self, name):
        result, out_dir = self.run_cli(name)
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        summary = json.loads(result.stdout)
        self.assertEqual(summary["status"], "ok")
        self.assertEqual(summary["observations"], 3)
        report = json.loads((out_dir / "report.json").read_text(encoding="utf-8"))
        self.assertEqual(report["schema"], "frob.wm.intervention-observations/1")
        self.assertEqual(report["configuration"]["seed"], "18446744073709551615")
        self.assertEqual(report["configuration"]["selection"], {"output_path": ["hidden_states", 1, "latent"]})
        self.assertEqual(report["mark"]["licences"], ["Synthetic-Test-Only"])
        self.assertFalse(any(report["authorization"].values()))
        self.assertTrue(report["controls"]["zero_edit"]["bit_identical"])
        self.assertTrue(report["controls"]["self_anchor"]["allclose"])
        self.assertEqual(report["shutdown"]["status"], "ok")
        self.assertEqual(report["shutdown"]["job"], "shutdown")
        for artifact in report["artifacts"]:
            self.read_array(out_dir, artifact)
            sidecar = json.loads((out_dir / (artifact["name"] + ".mark.json")).read_text())
            self.assertEqual(sidecar["licences"], ["Synthetic-Test-Only"])
        responses = [report["baseline"], report["source"]]
        responses.extend(control["response"] for control in report["controls"].values())
        responses.extend(observation["response"] for observation in report["observations"])
        for response in responses:
            self.assertEqual(response["model_mode"], "nexar-hf")
            self.assertEqual(response["initialization"], {"mode": "pretrained"})
            self.assertFalse(any(response["authorization"].values()))
            self.assertEqual(set(response["heads"]), {"ego_speed", "risk", "ego_path"})
        return report, out_dir

    def test_real_nonlinear_heads_source_anchor_and_deterministic_repetition(self):
        report, out_dir = self.successful_run("first")
        for index, (speed, max_abs, squared_l2) in enumerate(((1, 0, 0), (2, 7, 63), (3, 26, 760))):
            observation = report["observations"][index]
            heads = observation["heads"]
            self.assertEqual(heads["ego_speed"]["max_abs"], speed - 1)
            self.assertEqual(heads["ego_speed"]["squared_l2"], (speed - 1) ** 2)
            self.assertEqual(heads["ego_path"]["max_abs"], max_abs)
            self.assertEqual(heads["ego_path"]["squared_l2"], squared_l2)
            self.np.testing.assert_array_equal(
                self.read_array(out_dir, heads["ego_path"]["edited"]),
                [[speed, speed**2], [2 * speed, speed**3]],
            )
            self.assertAlmostEqual(float(self.read_array(out_dir, heads["risk"]["edited"])), speed / 10.0, places=7)
        for name, baseline in report["baseline"]["heads"].items():
            zero = report["controls"]["zero_edit"]["response"]["heads"][name]
            self.assertEqual(baseline["output"]["blake3"], zero["output"]["blake3"])
        repeated, _ = self.successful_run("repeat")
        self.assertEqual(
            [(item["name"], item["blake3"]) for item in report["artifacts"]],
            [(item["name"], item["blake3"]) for item in repeated["artifacts"]],
        )
        self.assertEqual(
            [item["response"]["edit"]["blake3"] for item in report["observations"]],
            [item["response"]["edit"]["blake3"] for item in repeated["observations"]],
        )

    def test_an_edited_unused_coordinate_has_zero_actual_head_effect(self):
        self.stage("source", [1.0, 3.0], (1, 2))
        for role in ("u", "v"):
            self.stage(role, [0.0, 1.0], (2, 1))
        report, out_dir = self.successful_run("unused")
        for observation in report["observations"]:
            for head in observation["heads"].values():
                self.assertEqual((head["max_abs"], head["squared_l2"]), (0.0, 0.0))
                self.assertEqual(head["baseline"]["blake3"], head["edited"]["blake3"])
        outputs = {item["name"]: item for item in report["observations"][-1]["response"]["outputs"]}
        self.np.testing.assert_array_equal(self.read_array(out_dir, outputs["dose_02.tap.npy"]), [[1, 3]])
        self.np.testing.assert_array_equal(self.read_array(out_dir, outputs["dose_02.encoder.npy"]), [[1, 0]])

    def test_stateful_checkpoint_fails_zero_control_before_any_sweep_report(self):
        config_path = self.checkpoint / "config.json"
        config = json.loads(config_path.read_text(encoding="utf-8"))
        config["plant_stateful"] = True
        config_path.write_text(json.dumps(config), encoding="utf-8")
        result, out_dir = self.run_cli("stateful")
        self.assertEqual(result.returncode, 2, result.stderr + result.stdout)
        error = json.loads(result.stderr)
        self.assertEqual(error["status"], "error")
        self.assertIn("zero-edit control changed", error["message"])
        self.assertFalse((out_dir / "report.json").exists())
        self.assertFalse(list(out_dir.glob("dose_*.npy")))
        self.assertTrue((out_dir / "baseline.head.ego_speed.npy").is_file())
        self.assertTrue((out_dir / "zero_edit.head.ego_speed.npy").is_file())


if __name__ == "__main__":
    unittest.main()

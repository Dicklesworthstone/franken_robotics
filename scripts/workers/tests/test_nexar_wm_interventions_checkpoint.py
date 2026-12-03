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
import struct
import sys
import tempfile
import textwrap
import unittest

from test_nexar_wm_checkpoint import CONFIG_SOURCE, MISSING_DEPS
import test_nexar_wm_worker as protocol


RUNNER = Path(__file__).resolve().parents[1] / "nexar_wm_interventions.py"

MODEL_SOURCE = """\
from dataclasses import dataclass
import json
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
        self._trace({"event": "load"})

    def _trace(self, event):
        path = getattr(self.config, "trace_file", None)
        if path is not None:
            with open(path, "a", encoding="utf-8") as handle:
                handle.write(json.dumps(event) + "\\n")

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
        self._trace({"event": "forward", "seed": torch.initial_seed(),
                     "frames": frames.detach().cpu().tolist(),
                     "hidden": hidden.detach().cpu().tolist()})
        center = hidden.mean(dim=0)
        speed = center[0]
        stateful_after = getattr(self.config, "plant_stateful_after", None)
        if (getattr(self.config, "plant_stateful", False)
                or (stateful_after is not None and self.forward_calls > stateful_after)):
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

    def run_cli(self, name, extra_args=()):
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
                *extra_args,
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

    def successful_run(self, name, extra_args=()):
        result, out_dir = self.run_cli(name, extra_args)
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

    def matched_control_manifest(self, *, private=False):
        self.stage("source", [3.0, 4.0], (1, 2))
        directory = self.root / "controls"
        directory.mkdir()
        factors = {
            "random_u": [0.0, 1.0], "random_v": [0.0, 1.0],
            "nuisance_u": [0.5, 0.0], "nuisance_v": [1.0, 0.0],
        }
        for name, values in factors.items():
            (directory / (name + ".npy")).write_bytes(protocol.npy_bytes(values, (2, 1)))
        if private:
            (directory / "random_v.npy.mark.json").write_text(json.dumps({
                "schema": "frob.wm.mark/1", "private_namespaces": ["partner-camera"],
                "licences": ["Synthetic-Test-Only"],
            }), encoding="utf-8")
        manifest = directory / "arms.json"
        manifest.write_text(json.dumps({
            "schema": "frob.wm.intervention-controls/1",
            "arms": [
                {"name": "unused_random", "kind": "random", "u": "random_u.npy", "v": "random_v.npy"},
                {"name": "scaled_nuisance", "kind": "nuisance", "u": "nuisance_u.npy", "v": "nuisance_v.npy"},
            ],
        }), encoding="utf-8")
        return manifest

    def test_real_matched_arms_share_forward_inputs_and_measure_distinct_head_effects(self):
        manifest = self.matched_control_manifest(private=True)
        trace_file = self.root / "actual-forwards.jsonl"
        config_path = self.checkpoint / "config.json"
        config = json.loads(config_path.read_text(encoding="utf-8"))
        config["trace_file"] = str(trace_file)
        config_path.write_text(json.dumps(config), encoding="utf-8")
        report, out_dir = self.successful_run("matched", ("--control-arms", str(manifest)))
        self.assertEqual(report["mark"]["private_namespaces"], ["partner-camera"])
        arms = report["control_arms"]
        self.assertEqual([(arm["name"], arm["kind"]) for arm in arms], [
            ("unused_random", "random"), ("scaled_nuisance", "nuisance"),
        ])
        primary = {
            "name": "primary", "kind": "primary", "inputs": report["inputs"],
            "controls": report["controls"], "observations": report["observations"],
        }
        source_tap = next(item for item in report["source"]["outputs"] if item["name"] == "source.tap.npy")
        base_tap = next(item for item in report["baseline"]["outputs"] if item["name"] == "baseline.tap.npy")
        self.assertEqual(report["inputs"]["anchor"]["blake3"], source_tap["blake3"])
        self.np.testing.assert_array_equal(self.read_array(out_dir, source_tap), [[3, 4]])

        def edit_digest(arm, alpha, anchor):
            identity = {
                "schema": "frob.wm.edit/1", "tap": "tap",
                "alpha_f64_le": struct.pack("<d", float(alpha)).hex(),
                "u": arm["inputs"]["u"]["blake3"], "v": arm["inputs"]["v"]["blake3"],
                "anchor": anchor["blake3"],
            }
            raw = json.dumps(identity, sort_keys=True, separators=(",", ":")).encode()
            binding = {
                "schema": "frob.wm.edit-binding/1", "base_edit_blake3": protocol.BLAKE3.hash_hex(raw),
                **report["configuration"]["selection"],
            }
            return protocol.BLAKE3.hash_hex(json.dumps(binding, sort_keys=True, separators=(",", ":")).encode())

        expected_speeds = {"primary": (1.0, 2.0, 3.0), "unused_random": (1.0, 1.0, 1.0),
                           "scaled_nuisance": (1.0, 1.5, 2.0)}
        expected_path_effects = {
            "primary": ((0.0, 0.0), (7.0, 63.0), (26.0, 760.0)),
            "unused_random": ((0.0, 0.0),) * 3,
            "scaled_nuisance": ((0.0, 0.0), (2.375, 8.453125), (7.0, 63.0)),
        }
        expected_measurements = {}
        for arm in (primary, *arms):
            self.assertTrue(arm["controls"]["zero_edit"]["bit_identical"])
            self.assertTrue(arm["controls"]["self_anchor"]["allclose"])
            self_receipt = arm["controls"]["self_anchor"]["response"]["edit"]
            self.assertEqual(self_receipt["blake3"], edit_digest(arm, 1.0, base_tap))
            for name, baseline in report["baseline"]["heads"].items():
                zero = arm["controls"]["zero_edit"]["response"]["heads"][name]
                self.assertEqual(baseline["output"]["blake3"], zero["output"]["blake3"])
            self.assertEqual([item["alpha"] for item in arm["observations"]], [0.0, 0.5, 1.0])
            for index, observation in enumerate(arm["observations"]):
                response, heads = observation["response"], observation["heads"]
                self.assertEqual(response["model_mode"], "nexar-hf")
                self.assertEqual(response["initialization"], {"mode": "pretrained"})
                self.assertFalse(any(response["authorization"].values()))
                self.assertEqual(response["edit"]["output_path"], report["configuration"]["selection"]["output_path"])
                self.assertEqual(response["edit"]["blake3"], edit_digest(arm, observation["alpha"], source_tap))
                speed = expected_speeds[arm["name"]][index]
                self.assertEqual(float(self.read_array(out_dir, heads["ego_speed"]["edited"])), speed)
                self.np.testing.assert_array_equal(
                    self.read_array(out_dir, heads["ego_path"]["edited"]),
                    [[speed, speed**2], [2 * speed, speed**3]],
                )
                self.assertAlmostEqual(float(self.read_array(out_dir, heads["risk"]["edited"])), speed / 10.0, places=7)
                self.assertEqual(
                    (heads["ego_path"]["max_abs"], heads["ego_path"]["squared_l2"]),
                    expected_path_effects[arm["name"]][index],
                )
                for head_name, effect in heads.items():
                    self.assertEqual(effect["baseline"], report["baseline"]["heads"][head_name]["output"])
                    expected_measurements[(arm["name"], observation["alpha"], head_name)] = {
                        "arm": arm["name"], "kind": arm["kind"], "alpha": observation["alpha"],
                        "head": head_name, "max_abs": effect["max_abs"], "squared_l2": effect["squared_l2"],
                        "baseline": effect["baseline"], "edited": effect["edited"],
                        "edit_blake3": response["edit"]["blake3"],
                    }
        self.assertEqual(len(report["measurements"]), 27)
        self.assertEqual({
            (row["arm"], row["alpha"], row["head"]): row for row in report["measurements"]
        }, expected_measurements)
        for role in ("u", "v"):
            self.assertEqual(
                arms[0]["inputs"][role]["blake3"],
                protocol.BLAKE3.hash_hex((manifest.parent / f"random_{role}.npy").read_bytes()),
            )
        unused_final = arms[0]["observations"][-1]
        tap_filename = unused_final["response"]["job_id"] + ".tap.npy"
        unused_tap = next(item for item in unused_final["response"]["outputs"] if item["name"] == tap_filename)
        self.np.testing.assert_array_equal(self.read_array(out_dir, unused_tap), [[1, 4]])
        for effect in unused_final["heads"].values():
            self.assertEqual((effect["max_abs"], effect["squared_l2"]), (0.0, 0.0))
            self.assertEqual(effect["baseline"]["blake3"], effect["edited"]["blake3"])
        for artifact in report["artifacts"]:
            sidecar = json.loads((out_dir / (artifact["name"] + ".mark.json")).read_text())
            self.assertEqual(sidecar["private_namespaces"], ["partner-camera"])
        self.assertEqual(
            json.loads((out_dir / "report.json.mark.json").read_text())["private_namespaces"],
            ["partner-camera"],
        )
        trace = [json.loads(line) for line in trace_file.read_text().splitlines()]
        self.assertEqual(sum(event["event"] == "load" for event in trace), 1)
        forwards = [event for event in trace if event["event"] == "forward"]
        self.assertEqual(len(forwards), 17)  # baseline + source + 3 * (2 controls + 3 doses)
        self.assertTrue(all(event["seed"] == 2**64 - 1 for event in forwards))
        self.assertEqual([event["frames"] for event in forwards], [[[1, 0]], [[3, 4]]] + [[[1, 0]]] * 15)
        self.assertEqual([event["hidden"] for event in forwards[2:8]], [[[1, 0]]] * 6)

    def test_failed_matched_control_prevents_every_arm_sweep_on_real_checkpoint(self):
        manifest = self.matched_control_manifest()
        config_path = self.checkpoint / "config.json"
        config = json.loads(config_path.read_text(encoding="utf-8"))
        # Baseline/source and the primary zero/self controls complete normally.
        # The first matched arm then exposes a stateful checkpoint forward.
        config["plant_stateful_after"] = 4
        config_path.write_text(json.dumps(config), encoding="utf-8")
        result, out_dir = self.run_cli("failed-matched", ("--control-arms", str(manifest)))
        self.assertEqual(result.returncode, 2, result.stderr + result.stdout)
        self.assertIn("zero-edit control changed", json.loads(result.stderr)["message"])
        self.assertFalse((out_dir / "report.json").exists())
        self.assertTrue((out_dir / "self_anchor.head.ego_speed.npy").is_file())
        self.assertTrue((out_dir / "c00_zero.head.ego_speed.npy").is_file())
        self.assertFalse(list(out_dir.glob("dose_*.npy")))
        self.assertFalse(list(out_dir.glob("c??_d??.*.npy")))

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

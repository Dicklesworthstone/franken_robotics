"""Offline integration through real Hugging Face loaders and the shipped worker.

A tiny custom checkpoint is authored in this test's temporary directory. The
test uses real AutoConfig/AutoModel loading in a subprocess, with no substituted
loader factories and no network or released-checkpoint downloads. It proves
adapter integration, not behavior of a released Nexar model.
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

import test_nexar_wm_worker as protocol


MISSING_DEPS = [
    name for name in ("numpy", "torch", "transformers", "safetensors")
    if importlib.util.find_spec(name) is None
]

CONFIG_SOURCE = """\
from transformers import PretrainedConfig


class FrobCheckpointConfig(PretrainedConfig):
    model_type = "frob-checkpoint-test"

    def __init__(self, **kwargs):
        super().__init__(**kwargs)
        self.input = {"dtype": "<f4", "rank": 2, "shape": [1, 2]}
        self.taps = {
            "read": ["encoder", "tap"], "write": ["tap"],
            "outputs": {"tap": ["hidden_states", 1, "latent"]},
        }
        self.heads = [
            {"name": "ego_speed", "kind": "speed", "output_shape": [], "unit": "m/s",
             "output_path": ["predictions", "motion", 0]},
            {"name": "risk", "kind": "collision-risk", "output_shape": [], "unit": "1",
             "output_path": ["predictions", "risk"]},
            {"name": "ego_path", "kind": "ego-path", "output_shape": [2, 2], "unit": "m",
             "output_path": ["predictions", "motion", 1]},
        ]
        self.auto_map = {
            "AutoConfig": "configuration_frob_checkpoint.FrobCheckpointConfig",
            "AutoModel": "modeling_frob_checkpoint.FrobCheckpointModel",
        }
"""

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
        self.post_init()

    def _init_weights(self, module):
        if isinstance(module, torch.nn.Linear):
            torch.nn.init.uniform_(module.weight, -0.5, 0.5)

    def forward(self, frames):
        tapped = self.tap(self.encoder(frames))
        # Attribute and mapping access must agree after the worker rebuilds a
        # ModelOutput; the selected leaf is nested inside a tuple and a dict.
        assert isinstance(tapped, TapOutput)
        assert tapped.hidden_states is tapped["hidden_states"]
        assert tapped.hidden_states[0] == ["unchanged"]
        assert tapped.hidden_states[1]["metadata"] == "retained"
        assert torch.equal(tapped.auxiliary, torch.ones_like(frames))
        hidden = tapped.hidden_states[1]["latent"]
        center = hidden.mean(dim=0)
        return PredictionOutput(auxiliary=center, predictions={
            "motion": (center[0] * 2.0, torch.stack((center, center * 2.0))),
            "risk": (center[1] + 1.0) / 4.0,
        })
"""


@unittest.skipIf(MISSING_DEPS, "optional dependencies unavailable: " + ", ".join(MISSING_DEPS))
class LocalCheckpointWorkerTests(unittest.TestCase):
    def read_response(self, proc):
        return protocol.WorkerProtocolTests.read_response(self, proc)

    def request(self, proc, value):
        return protocol.WorkerProtocolTests.request(self, proc, value)

    def stage(self, name, values, shape):
        payload = protocol.npy_bytes(values, shape)
        (self.scratch / name).write_bytes(payload)
        return {"name": name, "blake3": protocol.BLAKE3.hash_hex(payload)}

    def job(self, job_id, *, kind="infer", init="pretrained", init_seed=0, edit=None):
        params = {
            "seed": 41, "tap_layers": ["tap"], "init": init, "init_seed": init_seed,
        }
        if edit is not None:
            params.update(edit)
        return {
            "schema": "frob.wm.ipc/1", "job": kind, "job_id": job_id,
            "inputs": [self.frames], "params": params,
            "output_quota_bytes": 1024 * 1024,
        }

    def check_outputs(self, response):
        self.assertEqual(response["status"], "ok", response)
        self.assertEqual(response["model_mode"], "nexar-hf")
        self.assertEqual(set(response["heads"]), {"ego_speed", "risk", "ego_path"})
        self.assertEqual(len(response["outputs"]), 4)
        self.assertEqual(response["outputs"][0]["name"], response["job_id"] + ".tap.npy")
        arrays = {}
        for output in response["outputs"]:
            self.assertEqual(Path(output["name"]).name, output["name"])
            payload = (self.scratch / output["name"]).read_bytes()
            self.assertEqual(output["bytes"], len(payload))
            self.assertEqual(output["blake3"], protocol.BLAKE3.hash_hex(payload))
            arrays[output["name"]] = self.np.load(self.scratch / output["name"], allow_pickle=False)
        declared = {
            "ego_speed": ("speed", []),
            "risk": ("collision-risk", []),
            "ego_path": ("ego-path", [2, 2]),
        }
        for name, (kind, shape) in declared.items():
            head = response["heads"][name]
            self.assertEqual(head["kind"], kind)
            self.assertEqual(head["shape"], shape)
            self.assertIn(head["output"], response["outputs"][1:])
            self.assertEqual(list(arrays[head["output"]["name"]].shape), shape)
        self.assertEqual(response["speed_mps"], float(arrays[response["heads"]["ego_speed"]["output"]["name"]]))
        self.assertEqual(response["collision_risk"], float(arrays[response["heads"]["risk"]["output"]["name"]]))
        return arrays

    def test_real_float32_checkpoint_input_contract_edits_random_controls_and_shutdown(self):
        import numpy as np
        import torch

        self.np = np
        old_threads = torch.get_num_threads()
        old_rng = torch.get_rng_state()
        torch.set_num_threads(1)
        self.addCleanup(torch.set_num_threads, old_threads)
        self.addCleanup(torch.set_rng_state, old_rng)
        temp = tempfile.TemporaryDirectory(prefix="frob-hf-checkpoint-")
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.scratch = root / "scratch"
        self.scratch.mkdir()
        checkpoint = root / "tiny_checkpoint"
        checkpoint.mkdir()
        (checkpoint / "__init__.py").write_text("", encoding="utf-8")
        (checkpoint / "configuration_frob_checkpoint.py").write_text(
            textwrap.dedent(CONFIG_SOURCE), encoding="utf-8",
        )
        (checkpoint / "modeling_frob_checkpoint.py").write_text(
            textwrap.dedent(MODEL_SOURCE), encoding="utf-8",
        )
        package_name = "frob_checkpoint_fixture_" + format(id(self), "x")
        spec = importlib.util.spec_from_file_location(
            package_name, checkpoint / "__init__.py",
            submodule_search_locations=[str(checkpoint)],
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
        # Known pretrained weights are saved here, never baked into the model
        # constructor: AutoModel.from_config must really initialize randomly.
        with torch.no_grad():
            model.encoder.weight.copy_(torch.eye(2, dtype=torch.float32))
        self.assertEqual(model.encoder.weight.dtype, torch.float32)
        model.save_pretrained(checkpoint, safe_serialization=True)
        self.assertTrue((checkpoint / "model.safetensors").is_file())
        del model

        self.frames = self.stage("frames.npy", [1.0, 0.0], (1, 2))
        u = self.stage("u.npy", [1.0, 0.5], (2, 1))
        v = self.stage("v.npy", [1.0, 0.0], (2, 1))
        anchor = self.stage("anchor.npy", [3.0, 2.0], (2,))
        environment = dict(os.environ)
        environment.update({
            "HF_HUB_OFFLINE": "1", "TRANSFORMERS_OFFLINE": "1",
            "HF_HUB_DISABLE_TELEMETRY": "1",
            "HF_HOME": str(root / "hf-home"),
            "HF_HUB_CACHE": str(root / "hf-home" / "hub"),
            "HF_MODULES_CACHE": str(root / "hf-modules"),
            "XDG_CACHE_HOME": str(root / "cache"),
            "CUDA_VISIBLE_DEVICES": "",
            "OMP_NUM_THREADS": "1", "MKL_NUM_THREADS": "1", "OPENBLAS_NUM_THREADS": "1",
            "TOKENIZERS_PARALLELISM": "false",
        })
        proc = subprocess.Popen(
            [
                sys.executable, str(protocol.WORKER), "--mode", "nexar-hf",
                "--model-dir", str(checkpoint), "--device", "cpu",
                "--serve", "--scratch-dir", str(self.scratch),
            ],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            bufsize=0, cwd=self.scratch, env=environment,
        )

        def stop_worker():
            if proc.poll() is None:
                proc.kill()
            proc.communicate(timeout=5)

        self.addCleanup(stop_worker)
        description = self.request(proc, {
            "schema": "frob.wm.ipc/1", "job": "describe", "job_id": "describe",
            "inputs": [], "params": {},
        })
        self.assertEqual(description["status"], "ok", description)
        self.assertEqual(
            description["description"]["input"],
            {"dtype": "<f4", "rank": 2, "shape": [1, 2]},
        )
        self.assertTrue(description["description"]["supports_random_init"])
        self.assertEqual(description["description"]["taps"]["write"], ["tap"])
        self.assertEqual(
            description["description"]["taps"]["outputs"],
            {"tap": ["hidden_states", 1, "latent"]},
        )
        self.assertEqual(
            {head["name"] for head in description["description"]["heads"]},
            {"ego_speed", "risk", "ego_path"},
        )
        self.assertEqual(
            {head["name"]: head["output_path"] for head in description["description"]["heads"]},
            {
                "ego_speed": ["predictions", "motion", 0],
                "risk": ["predictions", "risk"],
                "ego_path": ["predictions", "motion", 1],
            },
        )

        # Transport is f64; the worker must honor the checkpoint's f32 boundary.
        # Equal element counts do not permit a reshape, and finite f64 values
        # which overflow f32 must be refused before invoking the checkpoint.
        for name, values, shape in (
            ("wrong-shape", [1.0, 0.0], (2, 1)),
            ("overflow", [1e300, 0.0], (1, 2)),
        ):
            request = self.job(name)
            request["inputs"] = [self.stage(name + "-input.npy", values, shape)]
            refused = self.request(proc, request)
            self.assertEqual(refused["status"], "invalid-input", refused)
            self.assertEqual(refused["outputs"], [])
            self.assertFalse(list(self.scratch.glob(name + ".*")))
            self.assertIsNone(proc.poll())

        base = self.request(proc, self.job("base"))
        base_arrays = self.check_outputs(base)
        np.testing.assert_array_equal(base_arrays["base.tap.npy"], [[1.0, 0.0]])
        np.testing.assert_array_equal(
            base_arrays[base["heads"]["ego_path"]["output"]["name"]], [[1.0, 0.0], [2.0, 0.0]],
        )
        self.assertEqual(base["speed_mps"], 2.0)
        self.assertEqual(base["collision_risk"], 0.25)

        # The gym only consumes two inline scalars, both selected by nested
        # output paths. Normal capture and edit requests still need files.
        request = self.job("gym")
        request["params"].update(head_sidecars=False, tap_layers=[])
        request["output_quota_bytes"] = 0
        before = set(self.scratch.iterdir())
        inline = self.request(proc, request)
        self.assertEqual(inline["status"], "ok", inline)
        self.assertEqual(inline["outputs"], [])
        self.assertNotIn("heads", inline)
        for key in ("speed_mps", "collision_risk", "device", "initialization"):
            self.assertEqual(inline[key], base[key])
        for invalid in (
            self.job("with-taps"),
            self.job("with-edit", kind="infer-edit",
                     edit={"tap": "tap", "alpha": 1.0, "edit": {"u": u, "v": v, "anchor": anchor}}),
        ):
            invalid["params"]["head_sidecars"] = False
            if invalid["job"] == "infer-edit":
                invalid["params"]["tap_layers"] = []
            refusal = self.request(proc, invalid)
            self.assertEqual(refusal["status"], "invalid-request", refusal)
            self.assertEqual(refusal["outputs"], [])
        self.assertEqual(set(self.scratch.iterdir()), before)

        zero = self.request(proc, self.job(
            "zero", kind="infer-edit",
            edit={"tap": "tap", "alpha": 0.0, "edit": {"u": u, "v": v, "anchor": anchor}},
        ))
        self.check_outputs(zero)
        self.assertEqual(
            [item["blake3"] for item in zero["outputs"]],
            [item["blake3"] for item in base["outputs"]],
        )

        edited = self.request(proc, self.job(
            "edited", kind="infer-edit",
            edit={"tap": "tap", "alpha": 1.0, "edit": {"u": u, "v": v, "anchor": anchor}},
        ))
        edited_arrays = self.check_outputs(edited)
        np.testing.assert_array_equal(edited_arrays["edited.tap.npy"], [[3.0, 1.0]])
        np.testing.assert_array_equal(
            edited_arrays[edited["heads"]["ego_path"]["output"]["name"]], [[3.0, 1.0], [6.0, 2.0]],
        )
        self.assertEqual(edited["speed_mps"], 6.0)
        self.assertEqual(edited["collision_risk"], 0.5)
        self.assertRegex(edited["edit"]["blake3"], r"^[0-9a-f]{64}$")
        normal = self.request(proc, self.job("normal"))
        self.check_outputs(normal)
        base_hashes = [item["blake3"] for item in base["outputs"]]
        self.assertEqual([item["blake3"] for item in normal["outputs"]], base_hashes)

        random_first = self.request(proc, self.job("random-first", init="random", init_seed="17"))
        self.check_outputs(random_first)
        self.assertEqual(random_first["initialization"], {"mode": "random", "seed": "17"})
        random_repeat = self.request(proc, self.job("random-repeat", init="random", init_seed=17))
        self.check_outputs(random_repeat)
        random_hashes = [item["blake3"] for item in random_first["outputs"]]
        self.assertEqual([item["blake3"] for item in random_repeat["outputs"]], random_hashes)
        self.assertNotEqual(random_hashes[0], base_hashes[0])
        random_other = self.request(proc, self.job("random-other", init="random", init_seed=18))
        self.check_outputs(random_other)
        self.assertNotEqual(random_other["outputs"][0]["blake3"], random_hashes[0])
        random_reload = self.request(proc, self.job("random-reload", init="random", init_seed=17))
        self.check_outputs(random_reload)
        self.assertEqual([item["blake3"] for item in random_reload["outputs"]], random_hashes)
        restored = self.request(proc, self.job("pretrained-again"))
        self.check_outputs(restored)
        self.assertEqual([item["blake3"] for item in restored["outputs"]], base_hashes)
        self.assertIsNone(proc.poll())

        stopped = self.request(proc, {
            "schema": "frob.wm.ipc/1", "job": "shutdown", "job_id": "stop",
            "inputs": [], "params": {},
        })
        self.assertEqual(stopped["status"], "ok")
        self.assertEqual(proc.wait(timeout=5), 0)
        self.assertEqual(proc.stdout.read(), b"")
        self.assertNotIn(b"Traceback", proc.stderr.read())

        # Use the same request and flags as SubprocessWorldModel::run_worker_once.
        # This checkpoint exposes ego_speed and risk under release-specific names.
        one_shot_dir = self.scratch / "one-shot"
        completed = subprocess.run(
            [sys.executable, str(protocol.WORKER), "--mode", "nexar-hf",
             "--model-dir", str(checkpoint), "--device", "cpu"],
            input=protocol.frame({
                "schema": "frob.wm.ipc/1", "frames_npy": str(self.scratch / self.frames["name"]),
                "out_dir": str(one_shot_dir), "seed": 41, "tap_layers": ["tap"],
            }), capture_output=True, check=True, timeout=45, env=environment,
        )
        size, = struct.unpack("<I", completed.stdout[:4])
        self.assertEqual(size, len(completed.stdout) - 4)
        one_shot = json.loads(completed.stdout[4:])
        for field in ("speed_mps", "collision_risk", "authorization"):
            self.assertEqual(one_shot[field], base[field])
        self.assertNotIn("heads", one_shot)
        self.assertEqual([p.name for p in one_shot_dir.iterdir()], ["tap.npy"])
        self.assertEqual((one_shot_dir / "tap.npy").read_bytes(), (self.scratch / "base.tap.npy").read_bytes())


if __name__ == "__main__":
    unittest.main()

"""Optional CPU Torch tests for the real worker adapter and model lifecycle.

Only the Hugging Face loader factories are substituted. Inference, random weight
initialization, activation hooks, and saved arrays use a real, small Torch model.
These synthetic-model tests are not evidence for a released Nexar checkpoint.
"""

import importlib.util
from pathlib import Path
import random
import sys
import tempfile
from types import ModuleType, SimpleNamespace
import unittest
from unittest import mock
import weakref

try:
    import numpy as np
    import torch
except ImportError:
    np = None
    torch = None


ROOT = Path(__file__).resolve().parents[3]
WORKER = ROOT / "scripts/workers/nexar_wm_worker.py"


def tiny_model(config, *, pretrained=False):
    class TinyModel(torch.nn.Module):
        def __init__(self):
            super().__init__()
            self.config = config
            self.encoder = torch.nn.Linear(3, 2, dtype=torch.float64)
            self.post = torch.nn.Linear(2, 2, dtype=torch.float64)
            # A local custom architecture can use all three RNGs during init.
            with torch.no_grad():
                self.encoder.bias.add_(random.random() + np.random.random())
                if pretrained:
                    self.encoder.weight.copy_(torch.tensor(
                        [[1.0, 2.0, 3.0], [0.0, -1.0, 1.0]], dtype=torch.float64,
                    ))
                    self.encoder.bias.copy_(torch.tensor([1.0, -1.0], dtype=torch.float64))
                    self.post.weight.copy_(torch.eye(2, dtype=torch.float64))
                    self.post.bias.zero_()
            self.fail_forward = False
            self.head_override = None
            self.attribute_heads = False

        def forward(self, frames):
            hidden = self.encoder(frames)
            if self.fail_forward:
                raise RuntimeError("injected forward failure")
            # Deliberately stochastic even in eval mode, to exercise the worker's
            # inference seed independently of the weight initialization seed.
            latent = self.post(hidden + torch.rand_like(hidden))
            heads = {
                "speed_mps": latent.sum(),
                "collision_risk": torch.sigmoid(latent.mean()),
            }
            if self.head_override is not None:
                heads = self.head_override
            return SimpleNamespace(**heads) if self.attribute_heads else heads

    return TinyModel()


@unittest.skipUnless(torch is not None and np is not None, "optional NumPy and CPU Torch are required")
class TorchWorkerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        threads = torch.get_num_threads()
        torch.set_num_threads(1)
        cls.addClassCleanup(torch.set_num_threads, threads)

    def setUp(self):
        torch_state = torch.get_rng_state()
        numpy_state = np.random.get_state()
        python_state = random.getstate()
        deterministic = torch.are_deterministic_algorithms_enabled()
        warn_only = torch.is_deterministic_algorithms_warn_only_enabled()
        self.addCleanup(torch.set_rng_state, torch_state)
        self.addCleanup(np.random.set_state, numpy_state)
        self.addCleanup(random.setstate, python_state)
        self.addCleanup(torch.use_deterministic_algorithms, deterministic, warn_only=warn_only)
        temporary = tempfile.TemporaryDirectory(prefix="frob-wm-torch-")
        self.addCleanup(temporary.cleanup)
        self.scratch = Path(temporary.name)
        spec = importlib.util.spec_from_file_location("frob_torch_worker_test", WORKER)
        self.worker = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.worker)
        self.frames = self.scratch / "frames.npy"
        np.save(self.frames, np.array([[0.5, -2.0, 3.0]], dtype=np.float64))
        self.digest = self.worker._blake3_module().hash_hex(self.frames.read_bytes())
        self.config = SimpleNamespace(to_dict=lambda: {
            "input": {"dtype": "<f8", "rank": 2},
            "heads": [
                {"name": "speed_mps", "kind": "speed", "output_shape": [], "unit": "m/s"},
                {"name": "collision_risk", "kind": "collision-risk", "output_shape": [], "unit": "1"},
            ],
        })
        self.calls = []
        self.model_refs = []
        self.resident_before_build = []
        self.config_rng_draws = 19
        self.fail_random = False

        def load_config(path, **options):
            self.assertEqual(path, "local-test-checkpoint")
            self.assertEqual(options, {"trust_remote_code": True, "local_files_only": True})
            self.calls.append("config")
            torch.rand(self.config_rng_draws)
            np.random.random(self.config_rng_draws)
            for _ in range(self.config_rng_draws):
                random.random()
            return self.config

        def build(pretrained):
            self.resident_before_build.append(sum(ref() is not None for ref in self.model_refs))
            model = tiny_model(self.config, pretrained=pretrained)
            self.model_refs.append(weakref.ref(model))
            return model

        def load_pretrained(path, **options):
            self.assertEqual(path, "local-test-checkpoint")
            self.assertEqual(options, {"trust_remote_code": True, "local_files_only": True})
            self.calls.append("pretrained")
            return build(True)

        def load_random(config, **options):
            self.assertIs(config, self.config)
            self.assertEqual(options, {"trust_remote_code": True})
            self.calls.append("random")
            if self.fail_random:
                raise RuntimeError("injected architecture initialization failure")
            return build(False)

        transformers = ModuleType("transformers")
        transformers.AutoConfig = SimpleNamespace(from_pretrained=load_config)
        transformers.AutoModel = SimpleNamespace(from_pretrained=load_pretrained, from_config=load_random)
        # Restore only `sys.modules["transformers"]` on cleanup: `mock.patch.dict(sys.modules, ...)`
        # evicts modules lazily imported by PyTorch 2.15 (such as `torch._inductor.test_operators`),
        # which breaks subsequent `torch.use_deterministic_algorithms(True)` calls.
        prev_transformers = sys.modules.get("transformers")
        sys.modules["transformers"] = transformers

        def _restore_transformers():
            if prev_transformers is None:
                sys.modules.pop("transformers", None)
            else:
                sys.modules["transformers"] = prev_transformers

        self.addCleanup(_restore_transformers)
        self.session = self.worker.WorkerSession(
            "nexar-hf", "local-test-checkpoint", "cpu", 2, str(self.scratch),
        )
        self.addCleanup(self.session.close)

    def infer(self, job_id, *, init="random", init_seed=123, seed=42, taps=None):
        return self.session.handle({
            "schema": "frob.wm.ipc/1", "job": "infer", "job_id": job_id,
            "inputs": [{"name": self.frames.name, "blake3": self.digest}],
            "params": {
                "init": init, "init_seed": init_seed, "seed": seed,
                "tap_layers": ["encoder", "post"] if taps is None else taps,
            },
        })

    def output_bytes(self, response):
        payloads = []
        for entry in response["outputs"]:
            data = (self.scratch / entry["name"]).read_bytes()
            self.assertEqual(entry["bytes"], len(data))
            self.assertEqual(entry["blake3"], self.worker._blake3_module().hash_hex(data))
            payloads.append(data)
        return payloads

    def assert_same_inference(self, left, right):
        self.assertEqual(left["speed_mps"], right["speed_mps"])
        self.assertEqual(left["collision_risk"], right["collision_risk"])
        self.assertEqual(self.output_bytes(left), self.output_bytes(right))

    def assert_no_hooks(self, model):
        for module in model.modules():
            self.assertEqual(len(module._forward_hooks), 0)

    def test_random_seed_reproduces_saved_activations_and_heads(self):
        first = self.infer("first", init_seed="18446744073709551615")
        second = self.infer("second", init_seed=2**64 - 1)
        self.assert_same_inference(first, second)
        self.assertEqual(first["initialization"], {"mode": "random", "seed": "18446744073709551615"})
        self.assertEqual(self.calls, ["config", "random"])
        self.assertTrue(torch.are_deterministic_algorithms_enabled())
        self.assertFalse(torch.is_deterministic_algorithms_warn_only_enabled())

    def test_different_initialization_seeds_change_weights_and_predictions(self):
        first = self.infer("seed-a", init_seed=10)
        second = self.infer("seed-b", init_seed=11)
        self.assertNotEqual(self.output_bytes(first)[0], self.output_bytes(second)[0])
        self.assertNotEqual(first["speed_mps"], second["speed_mps"])
        self.assertEqual(self.calls, ["config", "random", "config", "random"])

    def test_forward_seed_changes_inference_without_reconstructing_weights(self):
        first = self.infer("forward-a", seed=7)
        second = self.infer("forward-b", seed=8)
        repeated = self.infer("forward-a-again", seed=7)
        self.assertEqual(self.output_bytes(first)[0], self.output_bytes(second)[0])
        self.assertNotEqual(self.output_bytes(first)[1], self.output_bytes(second)[1])
        self.assert_same_inference(first, repeated)
        self.assertEqual(self.calls, ["config", "random"])

    def test_mode_switches_restore_pretrained_and_random_results_with_one_resident(self):
        pretrained = self.infer("pretrained-a", init="pretrained")
        random_result = self.infer("random-a", init_seed=17)
        pretrained_again = self.infer("pretrained-b", init="pretrained", init_seed=999)
        random_again = self.infer("random-b", init_seed=17)
        self.assert_same_inference(pretrained, pretrained_again)
        self.assert_same_inference(random_result, random_again)
        self.assertNotEqual(self.output_bytes(pretrained)[0], self.output_bytes(random_result)[0])
        self.assertEqual(pretrained["initialization"], {"mode": "pretrained"})
        self.assertEqual(self.resident_before_build, [0, 0, 0, 0])
        self.session.close()
        self.assertTrue(all(ref() is None for ref in self.model_refs))

    def test_config_lookup_rng_does_not_change_seeded_random_architecture(self):
        first = self.infer("config-draws", init_seed=91)
        self.session.close()
        self.config_rng_draws = 0
        second = self.infer("config-no-draws", init_seed=91)
        self.assert_same_inference(first, second)
        self.assertNotIn("pretrained", self.calls)

    def test_describe_preserves_random_model_and_reports_constructor_support(self):
        first = self.infer("before-describe")
        description = self.session.describe()
        self.assertTrue(description["supports_random_init"])
        self.assertIn("encoder", description["taps"]["read"])
        second = self.infer("after-describe")
        self.assert_same_inference(first, second)
        self.assertEqual(self.calls, ["config", "random"])

    def test_failed_construction_releases_old_model_and_later_job_recovers(self):
        first = self.infer("before-failure", init="pretrained")
        old = weakref.ref(self.session._model)
        self.fail_random = True
        with self.assertRaises(RuntimeError):
            self.infer("broken-constructor")
        self.assertIsNone(old())
        self.assertIsNone(self.session._model)
        self.assertFalse(list(self.scratch.glob("broken-constructor.*")))
        self.fail_random = False
        recovered = self.infer("after-failure", init="pretrained")
        self.assert_same_inference(first, recovered)

    def test_cold_and_cached_one_shot_inference_share_the_same_forward_seed(self):
        def request(output):
            return {
                "frames_npy": str(self.frames), "out_dir": str(self.scratch / output),
                "seed": 100, "tap_layers": ["encoder", "post"],
            }

        cold = self.worker.run_nexar_hf(request("cold"), "local-test-checkpoint", "cpu")
        warm = self.worker.run_nexar_hf(
            request("warm"), "local-test-checkpoint", "cpu",
            model=self.session._load_model(),
        )
        self.assertEqual(cold, warm)
        for tap in ("encoder", "post"):
            self.assertEqual(
                (self.scratch / "cold" / (tap + ".npy")).read_bytes(),
                (self.scratch / "warm" / (tap + ".npy")).read_bytes(),
            )

    def test_missing_or_invalid_scalar_heads_refuse_without_published_arrays(self):
        model = self.session._load_model("random", 123)
        invalid = [
            {"speed_mps": 1.0},
            {"collision_risk": 0.2},
            {"speed_mps": True, "collision_risk": 0.2},
            {"speed_mps": "0", "collision_risk": 0.2},
            {"speed_mps": float("nan"), "collision_risk": 0.2},
            {"speed_mps": 1.0, "collision_risk": float("inf")},
            {"speed_mps": torch.ones(2), "collision_risk": 0.2},
        ]
        for index, heads in enumerate(invalid):
            with self.subTest(heads=heads):
                model.head_override = heads
                with self.assertRaises(self.worker.WorkerError):
                    self.infer(f"bad-head-{index}")
                self.assert_no_hooks(model)
                self.assertFalse(list(self.scratch.glob(f"bad-head-{index}.*")))
        model.head_override = None
        model.attribute_heads = True
        self.assertEqual(self.infer("valid-attribute-heads")["status"], "ok")

    def test_nonfinite_activation_refuses_even_when_model_heads_are_finite(self):
        model = self.session._load_model("random", 123)
        with torch.no_grad():
            model.encoder.weight[0, 0] = float("nan")
        model.head_override = {"speed_mps": 1.0, "collision_risk": 0.2}
        with self.assertRaises(self.worker.WorkerError):
            self.infer("nan-activation")
        self.assertFalse(list(self.scratch.glob("nan-activation.*")))
        self.assert_no_hooks(model)

    def test_failed_tap_registration_does_not_leak_an_earlier_hook(self):
        model = self.session._load_model("random", 123)
        with self.assertRaises(self.worker.WorkerError):
            self.infer("missing-tap", taps=["encoder", "missing-module"])
        self.assert_no_hooks(model)
        self.assertFalse(list(self.scratch.glob("missing-tap.*")))
        with mock.patch.object(model.post, "register_forward_hook", side_effect=RuntimeError("hook failure")):
            with self.assertRaises(RuntimeError):
                self.infer("registration-failure")
        self.assert_no_hooks(model)
        self.assertEqual(self.infer("after-registration-failure")["status"], "ok")

    def test_failed_forward_does_not_leak_hooks_or_change_later_inference(self):
        baseline = self.infer("before-forward-failure")
        model = self.session._model
        model.fail_forward = True
        with self.assertRaises(RuntimeError):
            self.infer("forward-failure")
        self.assert_no_hooks(model)
        self.assertFalse(list(self.scratch.glob("forward-failure.*")))
        model.fail_forward = False
        self.assert_same_inference(baseline, self.infer("after-forward-failure"))


if __name__ == "__main__":
    unittest.main()


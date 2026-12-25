"""Publication and lineage integration for additional readout captures.

These tests use explicit file-authenticating protocol doubles. The separate
retention checkpoint regression exercises the production loader and hooks.
"""

import copy
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))

import test_nexar_wm_analysis as fixtures  # noqa: E402
from test_nexar_wm_capture import CaptureClient  # noqa: E402


class ReadoutClient(CaptureClient):
    """Protocol double with explicit selectors for both retained taps."""

    selection = {"output_path": [], "invocation": 0}

    def request(self, job, job_id, **kwargs):
        response = super().request(job, job_id, **kwargs)
        if job == "describe":
            taps = response["description"]["taps"]
            taps["outputs"]["downstream"] = []
            taps["invocations"]["downstream"] = 0
        return response


@unittest.skipUnless(fixtures.np is not None, "optional NumPy is required")
class ReadoutAnalysisTests(unittest.TestCase):
    selection = fixtures.CampaignAnalysisTests.selection
    effect_floor = fixtures.CampaignAnalysisTests.effect_floor
    write_json = staticmethod(fixtures.CampaignAnalysisTests.write_json)
    read_json = staticmethod(fixtures.CampaignAnalysisTests.read_json)
    destination = fixtures.CampaignAnalysisTests.destination
    arguments = fixtures.CampaignAnalysisTests.arguments
    analyze = fixtures.CampaignAnalysisTests.analyze
    refusal = fixtures.CampaignAnalysisTests.refusal

    @classmethod
    def setUpClass(cls):
        # Reuse the established train/heldout fixture without inheriting its
        # entire test suite. Both captures observe the same declared selectors.
        with patch.object(fixtures, "CaptureClient", ReadoutClient), patch.object(fixtures, "LocalClient", ReadoutClient):
            fixtures.CampaignAnalysisTests.setUpClass.__func__(cls)
        manifest = cls.read_json(cls.fixture / "capture-inputs.json")
        manifest["tap"] = "downstream"
        manifest["tap_selection"] = copy.deepcopy(cls.selection)
        manifest_path = cls.fixture / "readout-inputs.json"
        cls.write_json(manifest_path, manifest)
        client = type("ReadoutCaptureDouble", (ReadoutClient,), {"instances": []})
        with patch.object(fixtures.capturing, "WorkerClient", client):
            fixtures.capturing.capture_dataset(
                manifest=manifest_path, model_dir=cls.fixture / "checkpoint",
                out_dir=cls.fixture / "readout", mark="private:readout-request", seed=17,
            )
        captured = cls.read_json(cls.fixture / "capture" / "capture.json")
        cases = [{
            "name": f"evaluation-{index}", "group_id": row["group_id"],
            "frames_npy": cls.fixture / "capture" / row["frames"]["name"],
        } for index, row in enumerate(captured["rows"][4:16])]
        client = type("ReadoutCampaignDouble", (ReadoutClient,), {"instances": []})
        with patch.object(fixtures.experiment, "WorkerClient", client):
            fixtures.experiment.run_fitted_campaign(
                fit_bundle=cls.fixture / "fit" / "fit.json", cases=cases,
                model_dir=cls.fixture / "checkpoint", out_dir=cls.fixture / "readout-campaign",
                mark="private:campaign-request", seed=17, alphas=(0., 1.), read_taps=["downstream"],
            )

    def setUp(self):
        fixtures.CampaignAnalysisTests.setUp(self)
        self.campaign_path = self.root / "readout-campaign" / "report.json"
        self.readout_path = self.root / "readout" / "capture.json"

    def test_extra_capture_marks_are_joined_and_mutation_blocks_publication(self):
        captured = self.read_json(self.readout_path)
        raw_name = captured["rows"][0]["tap"]["name"]
        sidecar = self.readout_path.parent / (raw_name + ".mark.json")
        marked = self.read_json(sidecar)
        marked["private_namespaces"].append("readout-only-private")
        marked["licences"].append("Readout-Only-License")
        self.write_json(sidecar, marked)
        settings = {"activation_atol": 1e-10, "activation_rtol": 1e-10,
                    "readout_captures": [self.readout_path], "readout_ridge_alpha": 0.}
        report = self.analyze(**settings)
        self.assertIn("readout-request", report["mark"]["private_namespaces"])
        self.assertIn("readout-only-private", report["mark"]["private_namespaces"])
        self.assertIn("Readout-Only-License", report["mark"]["licences"])
        self.assertEqual(report["inputs"]["readout_0"]["blake3"], fixtures.capturing.hash_bytes(self.readout_path.read_bytes()))
        self.assertIn(raw_name, report["authenticated_artifacts"]["readout_0"])
        result = report["readout_retention"][0]
        self.assertEqual(result["tap"], "downstream")
        self.assertTrue(result["probe"]["edited_checkpoint_taps_verified"])
        self.assertFalse(result["checks"]["downstream_order_attested"])
        self.assertEqual(len(result["probe"]["arms"]), 4)
        self.assertAlmostEqual(result["probe"]["baseline"]["targets"][0]["r2"], 1.)
        self.assertIsNone(report["causal_use_verdict"])
        self.assertFalse(any(report["authorization"].values()))

        real_probe = fixtures.analysis.assess_probe_retention
        changed = False

        def weaken_after_arrays_are_read(*args, **kwargs):
            nonlocal changed
            result = real_probe(*args, **kwargs)
            self.write_json(sidecar, {"schema": fixtures.experiment.MARK_SCHEMA,
                                      "private_namespaces": [], "licences": []})
            changed = True
            return result

        with patch.object(fixtures.analysis, "assess_probe_retention", side_effect=weaken_after_arrays_are_read):
            self.refusal(**settings)
        self.assertTrue(changed, "the mutation must follow actual readout array consumption")

    def test_readout_capture_cannot_change_the_loaded_device(self):
        document = self.read_json(self.readout_path)
        document["description"]["device"] = "mps:0"
        self.write_json(self.readout_path, document)
        self.refusal(activation_atol=1e-10, activation_rtol=1e-10,
                     readout_captures=[self.readout_path], readout_ridge_alpha=0.)

    def test_readout_frames_must_belong_to_the_reported_input_and_job(self):
        for fault in ("input", "job"):
            with self.subTest(fault=fault):
                document = self.read_json(self.fixture / "readout" / "capture.json")
                if fault == "input":
                    document["inputs"]["frames"][0] = document["inputs"]["frames"][1]
                else:
                    document["rows"][0]["job_id"] = document["rows"][1]["job_id"]
                self.write_json(self.readout_path, document)
                self.refusal(activation_atol=1e-10, activation_rtol=1e-10,
                             readout_captures=[self.readout_path], readout_ridge_alpha=0.)

    def test_readout_configuration_requires_bounded_captures_and_explicit_ridge_and_tolerances(self):
        invalid = [
            {"readout_captures": str(self.readout_path)},
            {"readout_captures": [self.readout_path] * 9},
            {"readout_captures": [self.readout_path]},
            {"readout_captures": [self.readout_path], "readout_ridge_alpha": 0.},
            {"readout_ridge_alpha": 0.},
        ]
        invalid.extend({"readout_captures": [self.readout_path], "readout_ridge_alpha": value,
                        "activation_atol": 0., "activation_rtol": 0.}
                       for value in (-1., True, float("nan"), float("inf")))
        for settings in invalid:
            with self.subTest(settings=settings):
                self.refusal(**settings)


if __name__ == "__main__":
    unittest.main()

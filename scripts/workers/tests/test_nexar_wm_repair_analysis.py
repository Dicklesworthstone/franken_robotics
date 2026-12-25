"""Edited-training readout refits through the authenticated analysis pipeline.

The captures and campaigns use explicit file-authenticating protocol doubles.
Factor fitting, retained NPY data, analysis, probes, and publication are real;
the separate checkpoint regression covers production model loading and hooks.
"""

import inspect
from pathlib import Path
import sys
import unittest
from unittest.mock import patch


WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))

import test_nexar_wm_analysis as fixtures  # noqa: E402
import test_nexar_wm_readout_analysis as readout_fixtures  # noqa: E402


@unittest.skipUnless(fixtures.np is not None, "optional NumPy is required")
class RepairAnalysisTests(unittest.TestCase):
    selection = readout_fixtures.ReadoutAnalysisTests.selection
    effect_floor = readout_fixtures.ReadoutAnalysisTests.effect_floor
    write_json = staticmethod(fixtures.CampaignAnalysisTests.write_json)
    read_json = staticmethod(fixtures.CampaignAnalysisTests.read_json)
    destination = fixtures.CampaignAnalysisTests.destination
    arguments = fixtures.CampaignAnalysisTests.arguments
    analyze = fixtures.CampaignAnalysisTests.analyze
    refusal = fixtures.CampaignAnalysisTests.refusal
    rewrite_array_and_descriptors = fixtures.CampaignAnalysisTests.rewrite_array_and_descriptors

    @classmethod
    def setUpClass(cls):
        # Reuse fixture construction without inheriting either existing suite.
        readout_fixtures.ReadoutAnalysisTests.setUpClass.__func__(cls)
        captured = cls.read_json(cls.fixture / "capture" / "capture.json")
        for batch, indices in enumerate(([2, 0], [3, 1])):
            cases = [{
                "name": f"training-{index}", "group_id": captured["rows"][index]["group_id"],
                "frames_npy": cls.fixture / "capture" / captured["rows"][index]["frames"]["name"],
            } for index in indices]
            client = type("TrainingReadoutProtocolDouble", (readout_fixtures.ReadoutClient,), {"instances": []})
            with patch.object(fixtures.experiment, "WorkerClient", client):
                fixtures.experiment.run_fitted_campaign(
                    fit_bundle=cls.fixture / "fit" / "fit.json", cases=cases,
                    model_dir=cls.fixture / "checkpoint", out_dir=cls.fixture / f"training-campaign-{batch}",
                    mark=f"private:training-batch-{batch}", split_role="train", seed=17,
                    alphas=(0., 1.), read_taps=["downstream"],
                )

    def setUp(self):
        readout_fixtures.ReadoutAnalysisTests.setUp(self)
        self.training_paths = [self.root / f"training-campaign-{index}" / "report.json" for index in range(2)]

    def settings(self, **changes):
        return {"activation_atol": 1e-10, "activation_rtol": 1e-10,
                "readout_captures": [self.readout_path], "readout_ridge_alpha": 0.,
                "readout_training_campaigns": self.training_paths, **changes}

    def training_tap(self, *, tap="downstream", control=None):
        report = self.read_json(self.training_paths[0])
        case = report["cases"][0]
        response = (case["controls"][control]["response"] if control is not None else
                    next(item for item in case["observations"] if item["alpha"] == 1.)["response"])
        name = response["job_id"] + "." + tap + ".npy"
        return next(item for item in response["outputs"] if item["name"] == name)

    def test_interleaved_training_batches_bind_real_probe_inputs_marks_and_heldout_effects(self):
        np = fixtures.np
        descriptor = self.training_tap()
        sidecar = self.training_paths[0].parent / (descriptor["name"] + ".mark.json")
        mark = self.read_json(sidecar)
        mark["private_namespaces"].append("training-readout-only")
        mark["licences"].append("Training-Readout-License")
        self.write_json(sidecar, mark)
        captured = self.read_json(self.capture_path)
        raw_train = np.load(self.capture_path.parent / captured["latents"]["name"], allow_pickle=False)[:4]
        target_train = np.load(self.capture_path.parent / captured["targets"]["name"], allow_pickle=False)[:4]
        fitted = self.read_json(self.fit_path)
        primary = {role: np.load(self.fit_path.parent / fitted["primary"][role]["name"], allow_pickle=False)
                   for role in ("u", "v")}
        controls = self.read_json(self.fit_path.parent / fitted["control_arms"]["name"])["arms"]
        factors = [primary, *[{role: np.load(self.fit_path.parent / arm[role], allow_pickle=False)
                              for role in ("u", "v")} for arm in controls]]
        anchor = np.load(self.fit_path.parent / fitted["anchor"]["name"], allow_pickle=False)
        # Independent known transformation of this protocol double. This
        # expectation does not sort or concatenate the returned training runs.
        expected = np.stack([
            (raw_train - ((raw_train - anchor) @ arm["v"]) @ arm["u"].T) * np.array([2., 3.])
            for arm in factors
        ], axis=1)
        real_probe = fixtures.analysis.assess_probe_retention
        signature, checked = inspect.signature(real_probe), []

        def check_inputs_then_score(*args, **kwargs):
            values = signature.bind(*args, **kwargs).arguments
            np.testing.assert_allclose(values["train_latents"], raw_train * np.array([2., 3.]), atol=1e-12)
            np.testing.assert_array_equal(values["train_targets"], target_train)
            np.testing.assert_allclose(values["edited_train_latents"], expected, atol=1e-12, rtol=1e-12)
            self.assertEqual(values["train_groups"], ["train-a", "train-a", "train-b", "train-b"])
            self.assertEqual(len(values["heldout_targets"]), 12)
            self.assertEqual(len(values["heldout_groups"]), 12)
            checked.append(True)
            return real_probe(*args, **kwargs)

        with patch.object(fixtures.analysis, "assess_probe_retention", side_effect=check_inputs_then_score):
            report = self.analyze(**self.settings())
        self.assertEqual(checked, [True])
        self.assertEqual([case["capture_row"] for case in report["cases"]], list(range(4, 16)))
        for head in report["heads"].values():
            self.assertEqual(head["comparison"]["pairing"]["case_count"], 12)
            self.assertEqual(head["comparison"]["bounds"]["n"], 12)
        batches = report["training_campaigns"]
        self.assertEqual([[case["capture_row"] for case in batch["cases"]] for batch in batches], [[2, 0], [3, 1]])
        self.assertEqual([batch["input_role"] for batch in batches], ["training_campaign_0", "training_campaign_1"])
        for index, batch in enumerate(batches):
            self.assertTrue(batch["activation_checks"]["edited_checkpoint_taps_verified"])
            self.assertEqual(report["inputs"][batch["input_role"]]["blake3"],
                             fixtures.capturing.hash_bytes(self.training_paths[index].read_bytes()))
        self.assertIn(descriptor["name"], report["authenticated_artifacts"]["training_campaign_0"])
        self.assertIn("training-readout-only", report["mark"]["private_namespaces"])
        self.assertIn("Training-Readout-License", report["mark"]["licences"])
        self.assertIn("training-batch-1", report["mark"]["private_namespaces"])
        probe = report["readout_retention"][0]["probe"]
        self.assertTrue(probe["refitted"]["edited_training_checkpoint_taps_verified"])
        self.assertEqual(probe["refitted"]["training_capture_rows"], [0, 1, 2, 3])
        self.assertEqual([arm["name"] for arm in probe["refitted"]["arms"]], ["primary", *[arm["name"] for arm in controls]])
        self.assertIsNone(probe["self_repair_verdict"])
        self.assertIsNone(report["causal_use_verdict"])
        self.assertFalse(any(report["authorization"].values()))

    def test_incomplete_duplicate_or_heldout_batches_refuse_before_any_probe(self):
        for paths in ([self.training_paths[0]], [*self.training_paths, self.training_paths[0]], [self.campaign_path]):
            with self.subTest(paths=paths), patch.object(
                fixtures.analysis, "assess_probe_retention", wraps=fixtures.analysis.assess_probe_retention,
            ) as probe:
                self.refusal(**self.settings(readout_training_campaigns=paths))
                probe.assert_not_called()

    def test_edited_training_campaign_cannot_change_the_loaded_device(self):
        path = self.training_paths[0]
        document = self.read_json(path)
        document["cases"][0]["baseline"]["device"] = "mps:0"
        self.write_json(path, document)
        self.refusal(**self.settings())

    def test_wrong_dose_factors_and_control_activations_refuse_before_any_probe(self):
        report_path = self.training_paths[0]
        original_report = report_path.read_bytes()
        for defect in ("dose", "factor", "zero_control"):
            changed_path, original_array = None, None
            with self.subTest(defect=defect):
                try:
                    report = self.read_json(report_path)
                    if defect == "dose":
                        report["configuration"]["alphas"] = [0.]
                        self.write_json(report_path, report)
                    else:
                        original_provenance = report["fit_bundle"]
                        descriptor = (report["cases"][0]["inputs"]["u"] if defect == "factor" else
                                      self.training_tap(tap="hidden", control="zero_edit"))
                        changed_path = report_path.parent / descriptor["name"]
                        original_array = changed_path.read_bytes()
                        values = fixtures.np.load(changed_path, allow_pickle=False).copy()
                        values.flat[0] += .25
                        # Preserve truthful BLAKE3 and byte counts everywhere
                        # in the report; semantic checks must still refuse.
                        self.rewrite_array_and_descriptors(report_path, descriptor["name"], values)
                        if defect == "factor":
                            report = self.read_json(report_path)
                            report["fit_bundle"] = original_provenance
                            config = report["configuration"]
                            for case in report["cases"]:
                                for observation in case["observations"]:
                                    observation["response"]["edit"]["blake3"] = fixtures.experiment._edit_digest({
                                        "tap": config["tap"], "alpha": observation["alpha"], "edit": case["inputs"],
                                    }, config["selection"])
                                baseline = case["baseline"]
                                tap_name = baseline["job_id"] + "." + config["tap"].replace("/", "_") + ".npy"
                                anchor = next(item for item in baseline["outputs"] if item["name"] == tap_name)
                                case["controls"]["self_anchor"]["response"]["edit"]["blake3"] = fixtures.experiment._edit_digest({
                                    "tap": config["tap"], "alpha": 1., "edit": {**case["inputs"], "anchor": anchor},
                                }, config["selection"])
                            # Receipts now truthfully bind the changed staged
                            # factors too. The fit-to-factor comparison is
                            # necessary; stale edit identities cannot save it.
                            self.write_json(report_path, report)
                    with patch.object(fixtures.analysis, "assess_probe_retention",
                                      wraps=fixtures.analysis.assess_probe_retention) as probe:
                        if defect == "factor":
                            arguments = self.arguments(**self.settings())
                            with self.assertRaisesRegex(fixtures.analysis.AnalysisError,
                                                        "campaign factor differs from the authenticated fitted factor"):
                                fixtures.analysis.analyze_campaign(**arguments)
                            self.assertFalse((self.last_out / "analysis.json").exists())
                        else:
                            self.refusal(**self.settings())
                        probe.assert_not_called()
                finally:
                    report_path.write_bytes(original_report)
                    if changed_path is not None:
                        changed_path.write_bytes(original_array)

    def test_training_array_and_lineage_mutation_after_scoring_block_publication(self):
        descriptor = self.training_tap()
        array_path = self.training_paths[0].parent / descriptor["name"]
        sidecar = array_path.with_name(array_path.name + ".mark.json")
        real_probe = fixtures.analysis.assess_probe_retention
        for path, replacement in (
            (array_path, array_path.read_bytes() + b"changed-after-consumption"),
            (sidecar, b'{"schema":"frob.wm.mark/1","private_namespaces":[],"licences":[]}'),
        ):
            original, changed = path.read_bytes(), []

            def mutate_after_scoring(*args, **kwargs):
                result = real_probe(*args, **kwargs)
                self.assertIsNotNone(result["refitted"])
                path.write_bytes(replacement)
                changed.append(True)
                return result

            try:
                with self.subTest(path=path), patch.object(
                    fixtures.analysis, "assess_probe_retention", side_effect=mutate_after_scoring,
                ):
                    self.refusal(**self.settings())
                    self.assertEqual(changed, [True], "mutation must follow actual edited-training probe fitting")
            finally:
                path.write_bytes(original)


if __name__ == "__main__":
    unittest.main()

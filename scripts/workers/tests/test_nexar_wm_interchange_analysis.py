"""Authenticated interchange analysis with explicit protocol doubles.

Capture, factor fitting, campaign orchestration, retained arrays, statistics,
and publication all run unchanged. The double supplies known nonlinear heads;
the separate checkpoint regression exercises real model loading and hooks.
"""

import contextlib
import copy
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch


WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))

import test_nexar_wm_analysis as fixtures  # noqa: E402


@unittest.skipUnless(fixtures.np is not None, "optional NumPy is required")
class InterchangeAnalysisTests(unittest.TestCase):
    selection = fixtures.CampaignAnalysisTests.selection
    effect_floor = fixtures.CampaignAnalysisTests.effect_floor
    write_json = staticmethod(fixtures.CampaignAnalysisTests.write_json)
    read_json = staticmethod(fixtures.CampaignAnalysisTests.read_json)
    destination = fixtures.CampaignAnalysisTests.destination
    analyze = fixtures.CampaignAnalysisTests.analyze
    refusal = fixtures.CampaignAnalysisTests.refusal
    rewrite_array_and_descriptors = fixtures.CampaignAnalysisTests.rewrite_array_and_descriptors

    @classmethod
    def setUpClass(cls):
        temporary = tempfile.TemporaryDirectory(prefix="frob-interchange-analysis-")
        cls.addClassCleanup(temporary.cleanup)
        cls.fixture = Path(temporary.name)
        model = cls.fixture / "checkpoint"
        model.mkdir()
        cls.write_json(model / "config.json", {"model_type": "local-test"})
        train = [(-2., -1.), (2., -1.), (-2., 1.), (2., 1.)]
        base = [(10. + index, .125 * index) for index in range(10)]
        source = [(20. + index, -.25 * index) for index in range(10)]
        groups = ["train-a", "train-a", "train-b", "train-b"]
        groups += [f"base-{index:02d}" for index in range(10)]
        groups += [f"source-{index:02d}" for index in range(10)]
        manifest = {
            "schema": fixtures.capturing.INPUT_SCHEMA, "tap": "hidden",
            "tap_selection": copy.deepcopy(cls.selection), "model_weight_id": "cd" * 32,
            "split": {"train": ["train-a", "train-b"], "heldout": groups[4:]}, "cases": [],
        }
        for index, (value, group) in enumerate(zip(train + base + source, groups, strict=True)):
            path = cls.fixture / f"frames-{index}.npy"
            fixtures.np.save(path, fixtures.np.asarray([value], dtype="<f8"), allow_pickle=False)
            manifest["cases"].append({
                "name": f"capture-{index}", "group_id": group, "target": value[0],
                "frames": {"path": path.name, "blake3": fixtures.capturing.hash_bytes(path.read_bytes())},
            })
            if index == 14:
                cls.write_json(path.with_name(path.name + ".mark.json"), {
                    "schema": fixtures.experiment.MARK_SCHEMA,
                    "private_namespaces": ["donor-only"], "licences": ["Donor-License"],
                })
        manifest_path = cls.fixture / "capture-inputs.json"
        cls.write_json(manifest_path, manifest)
        capture_dir, fit_dir = cls.fixture / "capture", cls.fixture / "fit"
        client = type("InterchangeCaptureProtocolDouble", (fixtures.CaptureClient,), {
            "instances": [], "selection": copy.deepcopy(cls.selection),
        })
        with patch.object(fixtures.capturing, "WorkerClient", client):
            captured = fixtures.capturing.capture_dataset(
                manifest=manifest_path, model_dir=model, out_dir=capture_dir,
                mark="private:capture-request", seed=17,
            )
        fixtures.fitting.prepare_factors(
            manifest=capture_dir / "fit-inputs.json", out_dir=fit_dir, method="interchange",
            mark="private:fit-request", ridge_alpha=0., random_controls=2, seed=5,
        )
        cls.make_campaign(cls.fixture, captured, [(index, index) for index in range(10)], "campaign")
        # Removing pair 1 disconnects this graph if it is incorrectly rebuilt
        # after filtering: pairs 0 and 2 must retain their original component.
        connected = [(0, 0), (1, 0), (1, 1), *[(index, index) for index in range(2, 10)]]
        cls.make_campaign(cls.fixture, captured, connected, "connected-campaign")

    @classmethod
    def make_campaign(cls, root, captured, pairs, name):
        capture_dir = root / "capture"
        cases = []
        for index, (base_index, source_index) in enumerate(pairs):
            base, source = captured["rows"][4 + base_index], captured["rows"][14 + source_index]
            cases.append({
                "name": f"pair-{index}", "group_id": base["group_id"],
                "frames_npy": capture_dir / base["frames"]["name"],
                "source_group_id": source["group_id"],
                "source_frames_npy": capture_dir / source["frames"]["name"],
            })
        client = type("InterchangeCampaignProtocolDouble", (fixtures.LocalClient,), {
            "instances": [], "selection": copy.deepcopy(cls.selection),
        })
        with patch.object(fixtures.experiment, "WorkerClient", client):
            fixtures.experiment.run_fitted_campaign(
                fit_bundle=root / "fit" / "fit.json", cases=cases, model_dir=root / "checkpoint",
                out_dir=root / name, mark="private:campaign-request", seed=17, alphas=(0., .5, 1.),
            )
        if not client.instances[-1].closed:
            raise AssertionError("campaign protocol double did not close")

    def setUp(self):
        fixtures.CampaignAnalysisTests.setUp(self)

    def arguments(self, **changes):
        return fixtures.CampaignAnalysisTests.arguments(
            self, **{"alpha": .5, "activation_atol": 1e-10, "activation_rtol": 1e-10, **changes},
        )

    @staticmethod
    def raw_tap(response, tap="hidden"):
        name = response["job_id"] + "." + tap.replace("/", "_") + ".npy"
        return next(item for item in response["outputs"] if item["name"] == name)

    def refresh_receipts(self, document):
        """Keep staged-factor edit receipts truthful after a semantic mutation."""
        config = document["configuration"]
        zero = next(item for item in document["artifacts"] if item["name"] == "zero_u.npy")
        for case in document["cases"]:
            base = self.raw_tap(case["baseline"])
            for arm in [case, *case["control_arms"]]:
                factors = {**arm["inputs"], "anchor": case["inputs"]["anchor"]}
                for observation in arm["observations"]:
                    observation["response"]["edit"]["blake3"] = fixtures.experiment._edit_digest({
                        "tap": config["tap"], "alpha": observation["alpha"], "edit": factors,
                    }, config["selection"])
                for name, edit in (("zero_edit", {**factors, "u": zero}),
                                   ("self_anchor", {**factors, "anchor": base})):
                    arm["controls"][name]["response"]["edit"]["blake3"] = fixtures.experiment._edit_digest({
                        "tap": config["tap"], "alpha": 1., "edit": edit,
                    }, config["selection"])

    def test_cli_selected_dose_binds_sources_and_scores_actual_nonlinear_heads(self):
        output = self.destination("cli")
        arguments = [
            "--capture", str(self.capture_path), "--fit-bundle", str(self.fit_path),
            "--campaign", str(self.campaign_path), "--out-dir", str(output),
            "--mark", "public", "--alpha", "0.5", "--effect-floor", "1e-12",
            "--activation-atol", "1e-10", "--activation-rtol", "1e-10",
        ]
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            status = fixtures.analysis.main(arguments)
        self.assertEqual(status, 0, stderr.getvalue() + stdout.getvalue())
        self.assertEqual(json.loads(stdout.getvalue())["status"], "ok")
        report = self.read_json(output / "analysis.json")
        self.assertEqual(report["method"], "interchange")
        self.assertEqual([case["capture_row"] for case in report["cases"]], list(range(4, 14)))
        self.assertEqual([case["source_capture_row"] for case in report["cases"]], list(range(14, 24)))
        self.assertEqual(report["interchange_pairing"]["component_count"], 10)
        for head in report["heads"].values():
            self.assertEqual(head["comparison"]["bounds"]["n"], 10)
            self.assertEqual(head["comparison"]["pairing"]["unit"], "declared_group_component")
        fixtures.np.testing.assert_allclose(
            report["heads"]["speed"]["comparison"]["effects"]["primary"], [6.25] * 10,
        )
        expected_path_effects = [(25. + (10. * speed + 25.) ** 2) / 4. for speed in range(10, 20)]
        fixtures.np.testing.assert_allclose(
            report["heads"]["distance"]["comparison"]["effects"]["primary"], expected_path_effects,
        )
        doses = report["interchange_doses"]
        self.assertFalse(doses["calibration_available"])
        fixtures.np.testing.assert_allclose(doses["base_readouts"], fixtures.np.arange(10, 20)[:, None])
        fixtures.np.testing.assert_allclose(doses["source_readouts"], fixtures.np.arange(20, 30)[:, None])
        fixtures.np.testing.assert_allclose(doses["expected_primary_readouts"], fixtures.np.arange(15, 25)[:, None])
        fixtures.np.testing.assert_allclose(fixtures.np.asarray(doses["edited_readouts"])[:, 0],
                                            fixtures.np.arange(15, 25)[:, None])
        fixtures.np.testing.assert_allclose(doses["primary_interpolation_residuals"], 0., atol=1e-12)
        self.assertTrue(report["checks"]["source_anchor_activations_verified"])
        self.assertTrue(report["checks"]["heldout_source_predictions_match"])
        self.assertIn("donor-only", report["mark"]["private_namespaces"])
        self.assertIn("Donor-License", report["mark"]["licences"])
        self.assertIsNone(report["causal_use_verdict"])
        self.assertFalse(any(report["authorization"].values()))

    def test_shared_donor_repeated_base_and_filtered_bridge_keep_full_graph_units(self):
        self.campaign_path = self.root / "connected-campaign" / "report.json"
        real_manifold = fixtures.analysis.assess_manifold

        def retain_all_but_bridge(*args, **kwargs):
            result = real_manifold(*args, **kwargs)
            # The numerical distance kernel is still exercised; this explicit
            # mask controls which edge the integration layer must remove.
            mask = [True] * len(result["edited_in_domain"])
            mask[3:6] = [False] * 3
            result["edited_in_domain"] = mask
            return result

        with patch.object(fixtures.analysis, "assess_manifold", side_effect=retain_all_but_bridge):
            report = self.analyze(manifold_covariance_ridge=.01)
        self.assertEqual(len(report["cases"]), 11)
        self.assertEqual(report["cases"][1]["capture_row"], report["cases"][2]["capture_row"])
        self.assertNotEqual(report["cases"][1]["source_capture_row"], report["cases"][2]["source_capture_row"])
        components = report["interchange_pairing"]["case_component_ids"]
        self.assertEqual(components[:3], [components[0]] * 3)
        self.assertEqual(report["interchange_pairing"]["component_count"], 9)
        self.assertEqual(report["manifold"]["common_subset"]["case_indices"], [0, *range(2, 11)])
        for head in report["heads"].values():
            full, retained = head["comparison"], head["in_domain_comparison"]
            self.assertEqual(full["pairing"]["component_count"], 9)
            self.assertEqual(retained["pairing"]["component_count"], 9)
            self.assertIsNone(full["bounds"])
            self.assertIsNone(retained["bounds"])
            self.assertEqual(retained["bounds_unavailable_reason"], "fewer_than_ten_inference_units")
            self.assertEqual(retained["interchange_pairing"]["component_scope"], "full_campaign")
            self.assertEqual(retained["interchange_pairing"]["retained_case_component_ids"][:2], [components[0]] * 2)

    def test_interchange_source_requires_the_same_device_as_its_baseline(self):
        document = self.read_json(self.campaign_path)
        document["cases"][0]["source"]["device"] = "cuda:1"
        self.write_json(self.campaign_path, document)
        self.refusal()

    def test_interchange_donor_must_match_its_ordered_capture_input(self):
        captured = self.read_json(self.capture_path)
        frames = captured["inputs"]["frames"]
        frames[14] = frames[0]
        self.write_json(self.capture_path, captured)
        with patch.object(fixtures.analysis, "collect_activation_data",
                          wraps=fixtures.analysis.collect_activation_data) as collect:
            self.refusal()
            collect.assert_not_called()

    def test_training_source_bytes_cannot_be_relabelled_as_heldout(self):
        campaign, captured = self.read_json(self.campaign_path), self.read_json(self.capture_path)
        descriptor = campaign["cases"][0]["inputs"]["source_frames"]
        training = fixtures.np.load(self.capture_path.parent / captured["rows"][0]["frames"]["name"],
                                   allow_pickle=False)
        self.rewrite_array_and_descriptors(self.campaign_path, descriptor["name"], training)
        with patch.object(fixtures.analysis, "compare_interchange_effects",
                          wraps=fixtures.analysis.compare_interchange_effects) as compare:
            arguments = self.arguments()
            with self.assertRaisesRegex(fixtures.analysis.AnalysisError, "opposite captured partition"):
                fixtures.analysis.analyze_campaign(**arguments)
            compare.assert_not_called()
        self.assertFalse((self.last_out / "analysis.json").exists())

    def test_repeated_donor_still_requires_each_source_jobs_own_head(self):
        self.campaign_path = self.root / "connected-campaign" / "report.json"
        doc = self.read_json(self.campaign_path)
        source, other = (case["source"] for case in doc["cases"][:2])
        head = source["heads"]["speed"]
        donor = other["heads"]["speed"]["output"]
        self.assertEqual(head["output"]["blake3"], donor["blake3"])
        self.assertNotEqual(head["output"]["name"], donor["name"])
        index = source["outputs"].index(head["output"])
        source["outputs"][index] = head["output"] = donor
        self.write_json(self.campaign_path, doc)
        self.refusal()

    def test_truthful_wrong_anchor_source_activation_and_source_head_refuse(self):
        original_report = self.campaign_path.read_bytes()
        for defect in ("anchor_binding", "source_activation", "source_head"):
            changed_path, original_array = None, None
            with self.subTest(defect=defect):
                try:
                    document = self.read_json(self.campaign_path)
                    case = document["cases"][0]
                    if defect == "anchor_binding":
                        case["inputs"]["anchor"] = copy.deepcopy(self.raw_tap(case["baseline"]))
                        self.refresh_receipts(document)
                        self.write_json(self.campaign_path, document)
                    else:
                        descriptor = (self.raw_tap(case["source"]) if defect == "source_activation" else
                                      case["source"]["heads"]["speed"]["output"])
                        changed_path = self.campaign_path.parent / descriptor["name"]
                        original_array = changed_path.read_bytes()
                        values = fixtures.np.load(changed_path, allow_pickle=False).copy()
                        values.flat[0] += .25
                        self.rewrite_array_and_descriptors(self.campaign_path, descriptor["name"], values)
                        document = self.read_json(self.campaign_path)
                        self.refresh_receipts(document)
                        self.write_json(self.campaign_path, document)
                    with patch.object(fixtures.analysis, "compare_interchange_effects",
                                      wraps=fixtures.analysis.compare_interchange_effects) as compare:
                        self.refusal()
                        compare.assert_not_called()
                finally:
                    self.campaign_path.write_bytes(original_report)
                    if changed_path is not None:
                        changed_path.write_bytes(original_array)

    def test_source_array_and_lineage_mutation_after_scoring_block_publication(self):
        document = self.read_json(self.campaign_path)
        descriptor = self.raw_tap(document["cases"][0]["source"])
        array_path = self.campaign_path.parent / descriptor["name"]
        sidecar = array_path.with_name(array_path.name + ".mark.json")
        real_compare = fixtures.analysis.compare_interchange_effects
        for path, replacement in (
            (array_path, array_path.read_bytes() + b"changed-after-scoring"),
            (sidecar, b'{"schema":"frob.wm.mark/1","private_namespaces":[],"licences":[]}'),
        ):
            original, mutations = path.read_bytes(), []

            def mutate_after_scoring(*args, **kwargs):
                result = real_compare(*args, **kwargs)
                self.assertEqual(result["bounds"]["n"], 10)
                if not mutations:
                    path.write_bytes(replacement)
                    mutations.append(True)
                return result

            try:
                with self.subTest(path=path), patch.object(
                    fixtures.analysis, "compare_interchange_effects", side_effect=mutate_after_scoring,
                ):
                    self.refusal()
                    self.assertEqual(mutations, [True], "source mutation must follow real numerical comparison")
            finally:
                path.write_bytes(original)

    def test_interchange_requires_activation_checks_and_rejects_erasure_only_options(self):
        for settings in (
            {"activation_atol": None, "activation_rtol": None},
            {"alpha": .75},
            {"alpha": 1., "reprobe_ridge_alpha": 0.},
            {"alpha": 1., "reprobe_ridge_alpha": 0., "token_sample_size": 1},
            {"readout_captures": [self.capture_path], "readout_ridge_alpha": 0.,
             "readout_training_campaigns": [self.campaign_path]},
        ):
            with self.subTest(settings=settings), patch.object(
                fixtures.analysis, "compare_interchange_effects", wraps=fixtures.analysis.compare_interchange_effects,
            ) as compare:
                self.refusal(**settings)
                compare.assert_not_called()


if __name__ == "__main__":
    unittest.main()

"""Authenticated capture -> fit -> campaign -> effect-analysis regressions.

CaptureClient and LocalClient are explicit file-authenticating protocol doubles.
The production orchestration, factor fitting, retained arrays, and statistical
analysis run unchanged; these tests do not establish real-checkpoint behavior.
"""

import contextlib
import copy
import io
import json
from pathlib import Path
import shutil
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))

try:
    import numpy as np
except ImportError:
    np = None

if np is not None:
    import nexar_wm_analysis as analysis
    import nexar_wm_capture as capturing
    import nexar_wm_fit as fitting
else:
    analysis = capturing = fitting = None

import nexar_wm_interventions as experiment  # noqa: E402
from test_nexar_wm_capture import CaptureClient  # noqa: E402
from test_nexar_wm_interventions import LocalClient  # noqa: E402


@unittest.skipUnless(np is not None, "optional NumPy is required")
class ManifoldPairingTests(unittest.TestCase):
    def test_midpoint_ties_keep_whole_cases_in_the_common_subset(self):
        a, b = 1e6, 1e6 + .1
        activations = {
            "train_pooled": np.array([[a], [b]]),
            "natural_heldout_pooled": np.array([[a]]),
            "edited_pooled": np.array([[[a], [b]], [[b], [a]], [[a], [np.nextafter(b, np.inf)]]]),
        }
        layout = SimpleNamespace(controls=[{"name": "random"}], split={"heldout_rows": [2]}, method="leace")
        cases = [{"name": str(i), "group_id": f"g{i}"} for i in range(3)]
        report, retained = analysis._manifold_diagnostics(activations, layout, cases, 1., None)
        self.assertEqual(retained, [0, 1])
        self.assertEqual(report["common_subset"]["case_mask"], [True, True, False])
        self.assertEqual(report["common_subset"]["group_count"], 2)
        self.assertEqual([arm["outlier_count"] for arm in report["arms"]], [0, 1])
        self.assertFalse(report["group_independence_attested"])


@unittest.skipUnless(np is not None, "optional NumPy is required")
class CampaignAnalysisTests(unittest.TestCase):
    selection = {"output_path": [], "invocation": 0}
    effect_floor = 1e-12

    @staticmethod
    def write_json(path, document):
        path.write_text(json.dumps(document, allow_nan=False), encoding="utf-8")

    @staticmethod
    def read_json(path):
        return json.loads(path.read_text(encoding="utf-8"))

    @classmethod
    def setUpClass(cls):
        temporary = tempfile.TemporaryDirectory(prefix="frob-analysis-fixture-")
        cls.addClassCleanup(temporary.cleanup)
        cls.fixture = Path(temporary.name)
        model = cls.fixture / "checkpoint"
        model.mkdir()
        cls.write_json(model / "config.json", {"model_type": "local-test"})

        def mark_file(path, private, licence):
            cls.write_json(path, {
                "schema": experiment.MARK_SCHEMA,
                "private_namespaces": [private], "licences": [licence],
            })

        mark_file(model / "model.mark.json", "checkpoint-private", "Checkpoint-License")
        train = [[-2., -1.], [2., -1.], [-2., 1.], [2., 1.]]
        heldout = [[30. + index, -8. + .5 * (index % 3)] for index in range(12)]
        # A distinct second window in group 0 tests clustering without treating
        # repeated recordings as independent clips or repeating identical data.
        heldout.append([90., -3.])
        groups = ["train-a", "train-a", "train-b", "train-b"]
        heldout_groups = [f"heldout-{index:02d}" for index in range(12)]
        groups += [*heldout_groups, heldout_groups[0]]
        document = {
            "schema": capturing.INPUT_SCHEMA, "tap": "hidden",
            "tap_selection": copy.deepcopy(cls.selection),
            "model_weight_id": "ab" * 32,
            "split": {"train": ["train-a", "train-b"], "heldout": heldout_groups},
            "cases": [],
        }
        for index, (value, group) in enumerate(zip(train + heldout, groups, strict=True)):
            path = cls.fixture / f"frames-{index}.npy"
            np.save(path, np.asarray([value], dtype="<f8"), allow_pickle=False)
            document["cases"].append({
                "name": f"capture-{index}", "group_id": group,
                "frames": {"path": path.name, "blake3": capturing.hash_bytes(path.read_bytes())},
                "target": value[0] / 2 + value[1],
            })
            if index in (0, 4):
                label = "train" if index == 0 else "heldout"
                mark_file(path.with_name(path.name + ".mark.json"), label + "-frames", label + "-frame-license")
        manifest = cls.fixture / "capture-inputs.json"
        cls.write_json(manifest, document)
        mark_file(manifest.with_name(manifest.name + ".mark.json"), "capture-manifest", "Manifest-License")
        capture_out = cls.fixture / "capture"
        client = type("AnalysisCaptureProtocolDouble", (CaptureClient,), {
            "instances": [], "selection": copy.deepcopy(cls.selection),
        })
        with patch.object(capturing, "WorkerClient", client):
            captured = capturing.capture_dataset(
                manifest=manifest, model_dir=model, out_dir=capture_out,
                mark="private:capture-request", seed=17,
            )
        fit_out = cls.fixture / "fit"
        fitting.prepare_factors(
            manifest=capture_out / "fit-inputs.json", out_dir=fit_out,
            mark="private:fit-request", ridge_alpha=0., random_controls=3, seed=5,
        )
        campaign_client = type("AnalysisCampaignProtocolDouble", (LocalClient,), {
            "instances": [], "selection": copy.deepcopy(cls.selection),
        })
        cases = [{
            "name": f"evaluation-{index}", "group_id": row["group_id"],
            "frames_npy": capture_out / row["frames"]["name"],
        } for index, row in enumerate(captured["rows"][4:16])]
        with patch.object(experiment, "WorkerClient", campaign_client):
            experiment.run_fitted_campaign(
                fit_bundle=fit_out / "fit.json", cases=cases, model_dir=model,
                out_dir=cls.fixture / "campaign", mark="private:campaign-request",
                seed=17, alphas=(0., 1.),
            )

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="frob-analysis-test-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        shutil.copytree(self.fixture, self.root, dirs_exist_ok=True)
        self.capture_path = self.root / "capture" / "capture.json"
        self.fit_path = self.root / "fit" / "fit.json"
        self.campaign_path = self.root / "campaign" / "report.json"
        self.counter = 0

    def destination(self, label):
        self.counter += 1
        return self.root / f"{label}-{self.counter}"

    def arguments(self, **changes):
        result = {
            "capture": self.capture_path, "fit_bundle": self.fit_path,
            "campaign": self.campaign_path, "out_dir": self.destination("analysis"),
            "mark": "private:analysis-request", "alpha": 1., "effect_floor": self.effect_floor,
        }
        result.update(changes)
        self.last_out = result["out_dir"]
        return result

    def analyze(self, **changes):
        report = analysis.analyze_campaign(**self.arguments(**changes))
        self.assertEqual(self.read_json(self.last_out / "analysis.json"), report)
        self.assertFalse((self.last_out / "analysis.pending.json").exists())
        return report

    def refusal(self, **changes):
        arguments = self.arguments(**changes)
        with self.assertRaises(analysis.AnalysisError):
            analysis.analyze_campaign(**arguments)
        self.assertFalse((arguments["out_dir"] / "analysis.json").exists())

    def run_campaign(self, *, rows=None, fit_bundle=None, cases=None):
        if cases is None:
            rows = self.read_json(self.capture_path)["rows"][4:16] if rows is None else rows
            cases = [{
                "name": f"evaluation-{index}", "group_id": row["group_id"],
                "frames_npy": self.capture_path.parent / row["frames"]["name"],
            } for index, row in enumerate(rows)]
        out = self.destination("campaign")
        client = type("AnalysisAdditionalCampaignDouble", (LocalClient,), {
            "instances": [], "selection": copy.deepcopy(self.selection),
        })
        with patch.object(experiment, "WorkerClient", client):
            experiment.run_fitted_campaign(
                fit_bundle=fit_bundle or self.fit_path, cases=cases,
                model_dir=self.root / "checkpoint", out_dir=out,
                mark="private:campaign-request", seed=17, alphas=(0., 1.),
            )
        self.assertTrue(client.instances[-1].closed)
        return out / "report.json"

    def rewrite_fit_with_campaign_identity(self, document):
        self.write_json(self.fit_path, document)
        campaign = self.read_json(self.campaign_path)
        campaign["fit_bundle"]["report"].update(
            blake3=capturing.hash_bytes(self.fit_path.read_bytes()), bytes=self.fit_path.stat().st_size,
        )
        self.write_json(self.campaign_path, campaign)

    def test_train_only_variance_and_effects_are_recomputed_from_head_arrays(self):
        campaign = self.read_json(self.campaign_path)
        # These convenience summaries are not authenticated observations and
        # must not become the numerical source of truth for the analysis.
        for case in campaign["cases"]:
            for arm in [case, *case["control_arms"]]:
                for observation in arm["observations"]:
                    for head in observation["heads"].values():
                        head["squared_l2"] = 123456789.
        self.write_json(self.campaign_path, campaign)
        report = self.analyze()
        self.assertEqual(report["schema"], "frob.wm.intervention-analysis/1")
        self.assertIsNone(report["pooled_reprobe"])
        self.assertEqual([case["capture_row"] for case in report["cases"]], list(range(4, 16)))
        for name, variance, mean in (("speed", 4., 0.), ("distance", 20., [[0., 4.], [0., 8.]])):
            with self.subTest(head=name):
                normalization = report["heads"][name]["normalization"]
                self.assertEqual(normalization["variance"], variance)
                self.assertEqual(normalization["train_rows"], 4)
                self.assertEqual(normalization["convention"], "population_trace_covariance")
                np.testing.assert_array_equal(normalization["mean"], mean)
                expected = []
                for case in campaign["cases"]:
                    row = []
                    for arm in [case, *case["control_arms"]]:
                        observation = next(item for item in arm["observations"] if item["alpha"] == 1.)
                        head = observation["heads"][name]
                        before = np.load(self.campaign_path.parent / head["baseline"]["name"], allow_pickle=False)
                        after = np.load(self.campaign_path.parent / head["edited"]["name"], allow_pickle=False)
                        row.append(float(np.sum((after - before) ** 2)) / variance)
                    expected.append(row)
                expected = np.asarray(expected)
                comparison = report["heads"][name]["comparison"]
                np.testing.assert_allclose(comparison["effects"]["primary"], expected[:, 0], rtol=1e-13)
                np.testing.assert_allclose(comparison["effects"]["random"], expected[:, 1:], rtol=1e-13)
                self.assertEqual(comparison["bounds"]["n"], 12)
                self.assertEqual(comparison["bounds"]["df"], 11)
                self.assertEqual(comparison["bounds"]["one_sided_level"], .95)
                self.assertEqual(comparison["bounds"]["central_coverage"], .90)
                self.assertFalse(comparison["group_independence_attested"])
        # Held-out speeds dwarf the training variance and cannot enter it.
        captured = self.read_json(self.capture_path)
        all_speeds = [float(np.load(self.capture_path.parent / row["heads"]["speed"]["output"]["name"]))
                      for row in captured["rows"]]
        self.assertGreater(float(np.var(all_speeds)), 100 * report["heads"]["speed"]["normalization"]["variance"])

    def test_private_licence_chain_survives_without_authorization_or_causal_verdict(self):
        report = self.analyze(mark="public")
        expected_private, expected_licences = set(), set()
        for path in (self.capture_path, self.fit_path, self.campaign_path):
            mark = self.read_json(path)["mark"]
            expected_private.update(mark["private_namespaces"])
            expected_licences.update(mark["licences"])
        self.assertEqual(set(report["mark"]["private_namespaces"]), expected_private)
        self.assertEqual(set(report["mark"]["licences"]), expected_licences)
        self.assertTrue({"checkpoint-private", "train-frames", "heldout-frames", "capture-manifest"} <= expected_private)
        sidecar = self.read_json(self.last_out / "analysis.json.mark.json")
        for field in ("schema", "private_namespaces", "licences"):
            self.assertEqual(sidecar[field], report["mark"][field])
        for role, path in (("capture", self.capture_path), ("fit_bundle", self.fit_path), ("campaign", self.campaign_path)):
            self.assertEqual(report["inputs"][role]["blake3"], capturing.hash_bytes(path.read_bytes()))
        self.assertFalse(any(report["authorization"].values()))
        self.assertIsNone(report["causal_use_verdict"])
        self.assertFalse(report["model_identity_attested"])
        self.assertFalse(report["group_provenance_attested"])
        self.assertIn("no causal-use verdict", report["scope"])
        self.assertTrue(report["limitations"])

    def test_embedded_capture_marks_survive_public_analysis_and_sidecar(self):
        self.use_two_case_campaign()
        original = self.analyze(mark="public")
        captured, campaign = self.read_json(self.capture_path), self.read_json(self.campaign_path)
        used, unused = (captured["rows"][i]["heads"]["speed"]["output"]["name"] for i in (0, -1))
        self.assertIn(used, original["authenticated_artifacts"]["capture"])
        self.assertNotIn(unused, original["authenticated_artifacts"]["capture"])
        expected = copy.deepcopy(original["mark"])
        for item, label in ((captured["artifacts"][used], "training"),
                            (captured["artifacts"][unused], "unselected"),
                            (campaign["artifacts"][0], "campaign")):
            item["mark"] = {"schema": expected["schema"]}
            for field in ("private_namespaces", "licences"):
                # Shared restrictions must occur just once in either output.
                item["mark"][field] = [label + "-artifact", "shared-restriction"]
                expected[field] = sorted(set(expected[field]) | set(item["mark"][field]))
        self.write_json(self.capture_path, captured)
        self.write_json(self.campaign_path, campaign)
        report = self.analyze(mark="public")
        self.assertEqual(report["mark"], expected)
        sidecar = self.read_json(self.last_out / "analysis.json.mark.json")
        for field, values in expected.items():
            self.assertEqual(sidecar[field], values)
        self.assertIn(capturing.hash_bytes(self.capture_path.read_bytes()), sidecar["parents"])
        self.assertEqual(report["heads"], original["heads"])
        self.assertFalse(any(report["authorization"].values()))
        self.assertIsNone(report["causal_use_verdict"])

    def test_capture_inventory_counts_toward_the_joined_lineage_limits(self):
        self.use_two_case_campaign()
        inherited = self.analyze(mark="public")["mark"]
        captured = self.read_json(self.capture_path)
        name = captured["rows"][0]["heads"]["speed"]["output"]["name"]
        artifact = captured["artifacts"][name]
        for field in ("private_namespaces", "licences"):
            with self.subTest(field=field):
                mark = {"schema": inherited["schema"], "private_namespaces": [], "licences": []}
                mark[field] = [f"extra-{i:03d}" for i in range(256 - len(inherited[field]))]
                artifact["mark"] = mark
                self.write_json(self.capture_path, captured)
                exact = self.analyze(mark="public")["mark"][field]
                self.assertEqual(len(exact), 256)
                self.assertEqual(exact, sorted(inherited[field] + mark[field]))

                mark[field].append("extra-overflow")
                self.assertLessEqual(len(mark[field]), 256)
                self.write_json(self.capture_path, captured)
                args = self.arguments(mark="public")
                with self.assertRaisesRegex(analysis.AnalysisError, "lineage exceeds"):
                    analysis.analyze_campaign(**args)
                self.assertFalse((self.last_out / "analysis.json").exists())
                self.assertFalse((self.last_out / "analysis.json.mark.json").exists())

    def test_capture_and_fit_manifest_mismatch_refuses(self):
        fitted = self.read_json(self.fit_path)
        fitted["inputs"]["manifest"]["blake3"] = "0" * 64
        self.rewrite_fit_with_campaign_identity(fitted)
        self.refusal()

    def test_capture_and_fit_split_mismatch_refuses(self):
        captured = self.read_json(self.capture_path)
        split = captured["split"]
        group = split["heldout_groups"].pop(1)
        split["train_groups"].append(group)
        split["train_rows"].append(5)
        split["heldout_rows"].remove(5)
        self.write_json(self.capture_path, captured)
        self.refusal()

    def test_authenticated_fit_manifest_cannot_contradict_the_reported_split(self):
        manifest_path = self.capture_path.parent / "fit-inputs.json"
        manifest = self.read_json(manifest_path)
        moved = manifest["split"]["heldout"].pop(1)
        manifest["split"]["train"].append(moved)
        self.write_json(manifest_path, manifest)
        identity = {
            "blake3": capturing.hash_bytes(manifest_path.read_bytes()),
            "bytes": manifest_path.stat().st_size,
        }
        captured = self.read_json(self.capture_path)
        captured["fit_inputs"].update(identity)
        captured["artifacts"]["fit-inputs.json"].update(identity)
        self.write_json(self.capture_path, captured)
        fitted = self.read_json(self.fit_path)
        fitted["inputs"]["manifest"].update(identity)
        self.rewrite_fit_with_campaign_identity(fitted)
        # Every report digest now agrees, but the actual authenticated manifest
        # assigns a different training group. Reject before computing effects.
        with patch.object(analysis, "train_head_variance", wraps=analysis.train_head_variance) as calculate:
            self.refusal()
        calculate.assert_not_called()

    def test_campaign_fit_digest_mismatch_refuses(self):
        campaign = self.read_json(self.campaign_path)
        campaign["fit_bundle"]["report"]["blake3"] = "0" * 64
        self.write_json(self.campaign_path, campaign)
        self.refusal()

    def test_legacy_heldout_campaigns_without_split_role_remain_readable(self):
        campaign = self.read_json(self.campaign_path)
        campaign["configuration"].pop("split_role", None)
        campaign["fit_bundle"].pop("split_role", None)
        self.write_json(self.campaign_path, campaign)
        report = self.analyze()
        self.assertEqual(len(report["cases"]), 12)
        self.assertTrue(report["checks"]["heldout_frame_membership_checked"])
        self.assertEqual(report["heads"]["speed"]["comparison"]["bounds"]["n"], 12)

    def test_training_campaign_role_cannot_be_scored_as_heldout_effects(self):
        original = self.read_json(self.campaign_path)
        for location, role in (("configuration", "train"), ("fit_bundle", "train"),
                               ("configuration", "unknown"), ("configuration", True)):
            with self.subTest(location=location, role=role):
                campaign = copy.deepcopy(original)
                campaign[location]["split_role"] = role
                self.write_json(self.campaign_path, campaign)
                with patch.object(analysis, "train_head_variance", wraps=analysis.train_head_variance) as normalize:
                    self.refusal()
                normalize.assert_not_called()

    def use_two_case_campaign(self):
        # Exercise real requests and files, retaining just the two windows
        # needed to mix up jobs across cases in the negative tests.
        self.campaign_path = self.run_campaign(rows=self.read_json(self.capture_path)["rows"][4:6])

    def test_fitted_campaign_and_analysis_agree_at_default_anchor_tolerance(self):
        original = LocalClient.stage_array
        rows = self.read_json(self.capture_path)["rows"][4:6]
        changed = []

        def perturb_anchor(client, name, value):
            if name == "p00c00_self.head.speed.npy":
                baseline = value.item()
                self.assertEqual(baseline, 30.)
                limit = 1e-8 + 1e-6 * abs(baseline)
                # The difference fits the baseline tolerance, but exceeds
                # one calculated using the smaller observed speed.
                value = np.asarray(baseline - limit + 1e-11)
                changed.append(value.item())
            return original(client, name, value)

        with patch.object(LocalClient, "stage_array", perturb_anchor):
            campaign = self.run_campaign(rows=rows)
        self.assertEqual(len(changed), 1)
        self.assertTrue(np.isclose(changed[0], 30., rtol=1e-6, atol=1e-8))
        self.assertFalse(np.isclose(30., changed[0], rtol=1e-6, atol=1e-8))
        self.assertEqual(self.analyze(campaign=campaign)["heads"],
                         self.analyze(campaign=self.run_campaign(rows=rows))["heads"])

    def test_self_anchor_boolean_cannot_stand_in_for_a_numeric_endpoint(self):
        self.use_two_case_campaign()
        doc = self.read_json(self.campaign_path)
        config = doc["configuration"]
        for endpoint in (0., 1.):
            config["self_anchor_atol"] = endpoint
            for case in doc["cases"]:
                for arm in [case, *case["control_arms"]]:
                    arm["controls"]["self_anchor"]["atol"] = endpoint
            self.write_json(self.campaign_path, doc)
            self.assertTrue(self.analyze()["heads"])

            config["self_anchor_atol"] = bool(endpoint)
            self.write_json(self.campaign_path, doc)
            with self.subTest(endpoint=endpoint):
                self.refusal()

    def test_prediction_heads_cannot_borrow_another_jobs_output(self):
        # Even with an intact artifact inventory and a matching descriptor
        # in the response, a file belongs to just one inference job.
        self.use_two_case_campaign()
        first = self.analyze()["heads"]["speed"]["comparison"]["effects"]["primary"][0]
        self.assertAlmostEqual(first, 12.25)
        original = self.read_json(self.campaign_path)
        for role in ("primary", "random", "zero", "self", "baseline", "trajectory"):
            with self.subTest(role=role):
                doc = copy.deepcopy(original)
                case = doc["cases"][0]
                name = "distance" if role == "trajectory" else "speed"
                baseline = case["baseline"]
                zero = case["controls"]["zero_edit"]["response"]
                response = {
                    "primary": case["observations"][-1]["response"],
                    "random": case["control_arms"][0]["observations"][-1]["response"],
                    "zero": zero,
                    "self": case["control_arms"][0]["controls"]["self_anchor"]["response"],
                    "baseline": baseline,
                    "trajectory": case["observations"][-1]["response"],
                }[role]
                donor = zero if role == "baseline" else baseline
                head = response["heads"][name]
                index = response["outputs"].index(head["output"])
                replacement = donor["heads"][name]["output"]
                self.assertNotEqual(head["output"]["name"], replacement["name"])
                response["outputs"][index] = head["output"] = replacement
                self.write_json(self.campaign_path, doc)
                self.refusal()

    def test_capture_predictions_are_bound_to_the_training_and_heldout_rows(self):
        self.use_two_case_campaign()
        original = self.read_json(self.capture_path)
        for row, other in ((0, 1), (0, 2), (4, 5)):
            with self.subTest(row=row, other=other):
                doc = copy.deepcopy(original)
                dst, src = (doc["rows"][i]["heads"]["speed"] for i in (row, other))
                if other == 2:
                    # Equal values do not make two capture rows interchangeable.
                    self.assertEqual(dst["output"]["blake3"], src["output"]["blake3"])
                dst["output"] = src["output"]
                self.write_json(self.capture_path, doc)
                args = self.arguments()
                with self.assertRaisesRegex(analysis.AnalysisError, "prediction head.*job"):
                    analysis.analyze_campaign(**args)
                self.assertFalse((self.last_out / "analysis.json").exists())
        doc = copy.deepcopy(original)
        doc["rows"][0]["job_id"] = doc["rows"][1]["job_id"]
        doc["rows"][0]["heads"] = doc["rows"][1]["heads"]
        self.write_json(self.capture_path, doc)
        self.refusal()

    def test_response_and_request_must_describe_the_selected_inference(self):
        self.use_two_case_campaign()
        original = self.read_json(self.campaign_path)
        for defect in ("case", "control", "status", "mode", "job", "authorization", "numeric_flag",
                       "report_flag", "extra_flag", "receipt", "selection", "dose", "request", "request_dose",
                       "init_seed", "duplicate_output", "duplicate", "missing"):
            with self.subTest(defect=defect):
                doc = copy.deepcopy(original)
                case = doc["cases"][0]
                observation = case["observations"][-1]
                response = observation["response"]
                request = next(item for item in doc["requests"] if item["job_id"] == response["job_id"])
                if defect == "case":
                    observation["response"] = doc["cases"][1]["observations"][-1]["response"]
                elif defect == "control":
                    case["control_arms"][0]["controls"]["self_anchor"] = case["controls"]["self_anchor"]
                elif defect == "status":
                    response["status"] = "error"
                elif defect == "mode":
                    response["model_mode"] = "synthetic"
                elif defect == "job":
                    response["job"] = "infer"
                elif defect == "authorization":
                    response["authorization"]["execution_authorized"] = True
                elif defect == "numeric_flag":
                    response["authorization"]["hardware_safety_signoff"] = 0
                elif defect == "report_flag":
                    doc["authorization"]["execution_authorized"] = 0
                elif defect == "extra_flag":
                    response["authorization"]["additional_flag"] = False
                elif defect == "receipt":
                    response["edit"]["alpha"] = True
                elif defect == "selection":
                    response["edit"]["invocation"] = False
                elif defect == "dose":
                    doc["configuration"]["alphas"] = [0., True]
                elif defect == "request":
                    request["inputs"] = [doc["cases"][1]["inputs"]["frames"]]
                elif defect == "request_dose":
                    request["params"]["alpha"] = .5
                elif defect == "init_seed":
                    request["params"]["init_seed"] = "37"
                elif defect == "duplicate_output":
                    head = response["heads"]["speed"]["output"]
                    response["outputs"].append({**head, "blake3": "f" * 64})
                elif defect == "duplicate":
                    doc["requests"].append(request)
                else:
                    doc["requests"].remove(request)
                self.write_json(self.campaign_path, doc)
                with patch.object(analysis, "train_head_variance", wraps=analysis.train_head_variance) as variance:
                    self.refusal()
                    variance.assert_not_called()

    def test_prediction_contract_checks_tap_inventory_conditioning_and_output_budget(self):
        self.use_two_case_campaign()
        original = self.read_json(self.campaign_path)
        for defect in ("sensor", "pool", "unknown", "sidecars", "tap_missing", "tap_duplicate",
                       "no_read", "changed_input", "wrong_bytes", "extra_output", "missing_output",
                       "extra_head", "bool_quota", "small_quota", "over_quota", "total", "usage"):
            with self.subTest(defect=defect):
                doc = copy.deepcopy(original)
                response = doc["cases"][0]["control_arms"][1]["observations"][-1]["response"]
                request = next(r for r in doc["requests"] if r["job_id"] == response["job_id"])
                config = doc["configuration"]
                tap = next(item for item in response["outputs"] if item["name"].endswith(".hidden.npy"))
                if defect == "sensor":
                    request["params"]["sensor_speed_mps"] = 17.
                elif defect == "pool":
                    request["params"]["pool_tokens"] = True
                elif defect == "unknown":
                    request["params"]["unrecorded"] = 1
                elif defect == "sidecars":
                    request["params"]["head_sidecars"] = True
                elif defect in ("tap_missing", "tap_duplicate", "no_read"):
                    taps = {"tap_missing": [], "tap_duplicate": ["hidden", "hidden"],
                            "no_read": ["hidden", "undeclared"]}[defect]
                    config["read_taps"] = taps
                    for r in doc["requests"]:
                        if "tap_layers" in r["params"]:
                            r["params"]["tap_layers"] = taps
                elif defect == "changed_input":
                    doc["description"]["description"]["input"]["shape"][0] = True
                elif defect == "wrong_bytes":
                    tap["bytes"] += 1
                elif defect == "extra_output":
                    response["outputs"].append(doc["cases"][1]["baseline"]["outputs"][0])
                elif defect == "missing_output":
                    response["outputs"].remove(tap)
                elif defect == "extra_head":
                    response["heads"]["other"] = response["heads"]["speed"]
                elif defect == "bool_quota":
                    request["output_quota_bytes"] = True
                elif defect == "small_quota":
                    request["output_quota_bytes"] = sum(item["bytes"] for item in response["outputs"]) - 1
                elif defect == "over_quota":
                    request["output_quota_bytes"] = config["output_quota_bytes"] + 1
                elif defect == "total":
                    config["total_output_quota_bytes"] = doc["usage"]["retained_array_bytes"] - 1
                else:
                    doc["usage"]["retained_array_bytes"] -= 1
                self.write_json(self.campaign_path, doc)
                with patch.object(analysis, "train_head_variance", wraps=analysis.train_head_variance) as variance:
                    self.refusal()
                    variance.assert_not_called()

        # Each forward is allowed to use every last byte of its quota.
        for row in original["requests"]:
            if row["job"] in ("infer", "infer-edit"):
                row["output_quota_bytes"] = sum(item["bytes"] for item in original["artifacts"]
                                               if item["name"].startswith(row["job_id"] + "."))
        self.write_json(self.campaign_path, original)
        self.assertEqual(set(self.analyze()["heads"]), {"distance", "speed"})

    def test_campaign_session_requires_successful_unprivileged_control_jobs(self):
        self.use_two_case_campaign()
        original = self.read_json(self.campaign_path)
        capture = self.read_json(self.capture_path)
        for role in ("description", "shutdown", "capture_shutdown"):
            for key, bad in (("schema", "other"), ("job", "infer"), ("job_id", "wrong"),
                             ("model_mode", "synthetic"), ("status", "invalid-request"),
                             ("outputs", [{}]), ("authorization", {**analysis._authorization(),
                                                                   "execution_authorized": True})):
                with self.subTest(role=role, key=key):
                    doc, captured = copy.deepcopy(original), copy.deepcopy(capture)
                    response = captured["shutdown"] if role == "capture_shutdown" else doc[role]
                    response[key] = bad
                    self.write_json(self.capture_path, captured)
                    self.write_json(self.campaign_path, doc)
                    self.refusal()
        self.write_json(self.capture_path, capture)
        for job in ("describe", "shutdown"):
            for defect in ("missing", "inputs", "params", "job"):
                with self.subTest(job=job, defect=defect):
                    doc = copy.deepcopy(original)
                    request = next(row for row in doc["requests"] if row["job_id"] == job)
                    if defect == "missing":
                        doc["requests"].remove(request)
                    else:
                        request[defect] = {"inputs": [{}], "params": {"seed": "42"}, "job": "infer"}[defect]
                    self.write_json(self.campaign_path, doc)
                    self.refusal()

    def test_analysis_binds_actual_devices_to_the_capture_and_each_selected_prediction(self):
        self.use_two_case_campaign()
        capture = self.read_json(self.capture_path)
        campaign = self.read_json(self.campaign_path)
        # The protocol fixture predates device reporting. Keep its results
        # readable, then add consistent recorded evidence (no GPU execution).
        legacy = self.analyze()
        capture["settings"]["device"] = campaign["configuration"]["device"] = "cuda"
        capture["description"]["device"] = campaign["description"]["description"]["device"] = "cuda:2"
        for case in campaign["cases"]:
            case["baseline"]["device"] = "cuda:2"
            for arm in [case, *case["control_arms"]]:
                for row in [*arm["controls"].values(), *arm["observations"]]:
                    row["response"]["device"] = "cuda:2"
        self.write_json(self.capture_path, capture)
        self.write_json(self.campaign_path, campaign)
        self.assertEqual(self.analyze()["heads"], legacy["heads"])

        case = campaign["cases"][0]
        for role, entry in (
            ("capture", capture["description"]), ("campaign", campaign["description"]["description"]),
            ("baseline", case["baseline"]), ("edit", case["observations"][-1]["response"]),
            ("primary_zero", case["controls"]["zero_edit"]["response"]),
            ("control", case["control_arms"][0]["observations"][-1]["response"]),
            ("control_self", case["control_arms"][0]["controls"]["self_anchor"]["response"]),
        ):
            for value in ("cuda:3", "cpu", None, "absent"):
                with self.subTest(role=role, device=value):
                    if value == "absent":
                        entry.pop("device")
                    else:
                        entry["device"] = value
                    self.write_json(self.capture_path, capture)
                    self.write_json(self.campaign_path, campaign)
                    entry["device"] = "cuda:2"
                    with patch.object(analysis, "train_head_variance", wraps=analysis.train_head_variance) as variance:
                        self.refusal()
                        variance.assert_not_called()

    def test_matching_malformed_settings_do_not_establish_worker_identity(self):
        self.use_two_case_campaign()
        capture = self.read_json(self.capture_path)
        campaign = self.read_json(self.campaign_path)
        for key, invalid in (
            ("seed", (True, 17, None, "-1", "017", str(2**64))),
            ("device", (None, "auto", "gpu", "cuda:3")),
        ):
            for value in invalid:
                with self.subTest(key=key, value=value):
                    a, b = copy.deepcopy(capture), copy.deepcopy(campaign)
                    a["settings"][key] = b["configuration"][key] = value
                    if key == "seed":
                        for request in b["requests"]:
                            if "seed" in request["params"]:
                                request["params"]["seed"] = value
                    self.write_json(self.capture_path, a)
                    self.write_json(self.campaign_path, b)
                    self.refusal()
        for defect in ("backend", "capture_selector", "campaign_selector", "wrong_backend", "bad_ordinal"):
            with self.subTest(defect=defect):
                a, b = copy.deepcopy(capture), copy.deepcopy(campaign)
                if defect == "backend":
                    a["description"]["model_type"] = "badas3"
                elif defect == "capture_selector":
                    a["tap_selection"]["invocation"] = False
                elif defect == "campaign_selector":
                    b["configuration"]["selection"]["invocation"] = False
                else:
                    value = "cuda:0" if defect == "wrong_backend" else "cpu:invalid"
                    a["description"]["device"] = b["description"]["description"]["device"] = value
                self.write_json(self.capture_path, a)
                self.write_json(self.campaign_path, b)
                self.refusal()

    def test_selector_seed_device_and_checkpoint_identity_mismatches_refuse(self):
        original = self.read_json(self.campaign_path)
        changes = [
            ("configuration", "selection", {"output_path": [], "invocation": 1}),
            ("configuration", "seed", "18"), ("configuration", "device", "cuda"),
            ("identities", "checkpoint_config_blake3", "0" * 64),
            ("identities", "worker_script_blake3", "0" * 64),
        ]
        for section, key, value in changes:
            with self.subTest(field=key):
                changed = copy.deepcopy(original)
                changed[section][key] = value
                self.write_json(self.campaign_path, changed)
                self.refusal()

    def test_mutated_captured_training_or_edited_head_array_refuses(self):
        captured = self.read_json(self.capture_path)
        campaign = self.read_json(self.campaign_path)
        paths = [
            self.capture_path.parent / captured["rows"][0]["heads"]["speed"]["output"]["name"],
            self.campaign_path.parent / campaign["cases"][0]["observations"][-1]["heads"]["speed"]["edited"]["name"],
        ]
        for path in paths:
            with self.subTest(artifact=path.name):
                original = path.read_bytes()
                try:
                    np.save(path, np.asarray(999.), allow_pickle=False)
                    self.refusal()
                finally:
                    path.write_bytes(original)

    def test_training_head_privacy_cannot_be_removed_during_calculation(self):
        captured = self.read_json(self.capture_path)
        name = captured["rows"][0]["heads"]["speed"]["output"]["name"]
        sidecar = self.capture_path.parent / (name + ".mark.json")
        marked = self.read_json(sidecar)
        marked["private_namespaces"].append("analysis-only-private")
        marked["licences"].append("Analysis-Only-License")
        real_variance = analysis.train_head_variance
        for mutation in ("remove", "weaken"):
            with self.subTest(mutation=mutation):
                self.write_json(sidecar, marked)
                changed = False

                def change_after_head_read(values):
                    nonlocal changed
                    if not changed:
                        changed = True
                        if mutation == "remove":
                            sidecar.unlink()
                        else:
                            self.write_json(sidecar, {
                                "schema": experiment.MARK_SCHEMA,
                                "private_namespaces": [], "licences": [],
                            })
                    return real_variance(values)

                with patch.object(analysis, "train_head_variance", side_effect=change_after_head_read):
                    self.refusal()
                self.assertTrue(changed, "regression must reach actual training-head calculation")

    def test_path_traversal_and_symlink_bundle_parent_refuse(self):
        original = self.read_json(self.capture_path)
        captured = copy.deepcopy(original)
        descriptor = captured["rows"][0]["heads"]["speed"]["output"]
        old_name = descriptor["name"]
        (self.root / "outside.npy").write_bytes((self.capture_path.parent / old_name).read_bytes())
        descriptor["name"] = "../outside.npy"
        artifact = captured["artifacts"].pop(old_name)
        artifact["name"] = descriptor["name"]
        captured["artifacts"][descriptor["name"]] = artifact
        self.write_json(self.capture_path, captured)
        self.refusal()
        self.write_json(self.capture_path, original)
        linked = self.root / "linked-capture"
        linked.symlink_to(self.capture_path.parent, target_is_directory=True)
        self.refusal(capture=linked / "capture.json")

    def test_random_control_factor_mismatch_refuses(self):
        campaign = self.read_json(self.campaign_path)
        case = campaign["cases"][0]
        case["control_arms"][0]["inputs"]["u"] = copy.deepcopy(case["inputs"]["u"])
        self.write_json(self.campaign_path, campaign)
        self.refusal()

    def test_repeated_groups_cluster_before_inference_and_disable_clip_bounds(self):
        campaign = self.run_campaign(rows=self.read_json(self.capture_path)["rows"][4:])
        grouped = self.analyze(campaign=campaign)
        for result in grouped["heads"].values():
            comparison = result["comparison"]
            self.assertEqual(comparison["pairing"]["unit"], "declared_group")
            self.assertEqual(comparison["pairing"]["case_count"], 13)
            self.assertEqual(comparison["pairing"]["group_count"], 12)
            self.assertEqual(sorted(comparison["pairing"]["unit_sizes"]), [1] * 11 + [2])
            self.assertEqual(comparison["bounds"]["n"], 12)
            self.assertEqual(comparison["aa"]["bounds"]["n"], 12)
            first = comparison["pairing"]["unit_ids"].index("heldout-00")
            primary = np.maximum(np.asarray(comparison["effects"]["primary"]), self.effect_floor)
            random = np.maximum(np.asarray(comparison["effects"]["random"]), self.effect_floor)
            self.assertAlmostEqual(comparison["pairs"]["a"][first], float(np.mean(primary[[0, 12]])))
            self.assertAlmostEqual(comparison["pairs"]["b"][first], float(np.mean(random[[0, 12]])))
        descriptive = self.analyze(campaign=campaign, pairing_unit="clip")
        for result in descriptive["heads"].values():
            comparison = result["comparison"]
            self.assertIsNone(comparison["bounds"])
            self.assertEqual(comparison["bounds_unavailable_reason"], "repeated_groups_in_clip_mode")
            self.assertIsNone(comparison["aa"]["bounds"])

    def test_small_sample_publishes_effects_without_confidence_bounds(self):
        campaign = self.run_campaign(rows=self.read_json(self.capture_path)["rows"][4:7])
        report = self.analyze(campaign=campaign)
        for result in report["heads"].values():
            comparison = result["comparison"]
            self.assertEqual(len(comparison["effects"]["primary"]), 3)
            self.assertIsNone(comparison["bounds"])
            self.assertEqual(comparison["bounds_unavailable_reason"], "fewer_than_ten_inference_units")
            self.assertIsNone(comparison["aa"]["bounds"])

    def test_one_random_arm_retains_comparison_but_has_no_aa_bound(self):
        out = self.destination("one-arm-fit")
        fitting.prepare_factors(
            manifest=self.capture_path.parent / "fit-inputs.json", out_dir=out,
            mark="private:fit-request", ridge_alpha=0., random_controls=1, seed=5,
        )
        bundle = out / "fit.json"
        campaign = self.run_campaign(fit_bundle=bundle)
        report = self.analyze(fit_bundle=bundle, campaign=campaign)
        for result in report["heads"].values():
            comparison = result["comparison"]
            self.assertEqual(np.asarray(comparison["effects"]["random"]).shape, (12, 1))
            self.assertEqual(comparison["bounds"]["n"], 12)
            self.assertIsNone(comparison["aa"])
            self.assertEqual(comparison["aa_unavailable_reason"], "fewer_than_two_random_arms")

    def test_uncaptured_and_reused_training_frames_refuse(self):
        rows = self.read_json(self.capture_path)["rows"]
        uncaptured = self.root / "uncaptured.npy"
        np.save(uncaptured, np.asarray([[201., -8.]]), allow_pickle=False)
        train_frame = self.capture_path.parent / rows[0]["frames"]["name"]
        for frames in (uncaptured, train_frame):
            with self.subTest(frames=frames.name):
                campaign = self.run_campaign(cases=[{
                    "name": "declared-heldout", "group_id": "heldout-00", "frames_npy": frames,
                }])
                self.refusal(campaign=campaign)

    def test_swapped_frame_references_cannot_hide_a_training_duplicate(self):
        self.use_two_case_campaign()
        document = self.read_json(self.capture_path)
        train, other, heldout = (document["rows"][i]["frames"] for i in (0, 1, 4))
        # Plant a genuine duplicate in the staged training file. Keep its
        # own filename and make all three records agree on the new bytes.
        clip = (self.capture_path.parent / heldout["name"]).read_bytes()
        (self.capture_path.parent / train["name"]).write_bytes(clip)
        train.update(bytes=len(clip), blake3=capturing.hash_bytes(clip))
        document["artifacts"][train["name"]].update(train)
        document["inputs"]["frames"][0] = document["inputs"]["frames"][4]
        self.write_json(self.capture_path, document)
        with self.assertRaisesRegex(analysis.AnalysisError, "opposite captured partition"):
            analysis.analyze_campaign(**self.arguments())
        self.assertFalse((self.last_out / "analysis.json").exists())

        for fault in ("pointer", "pointer_and_source", "digest", "digest_and_source"):
            with self.subTest(fault=fault):
                bad = copy.deepcopy(document)
                if fault.startswith("pointer"):
                    bad["rows"][0]["frames"] = other
                else:
                    bad["rows"][0]["frames"]["blake3"] = other["blake3"]
                    bad["artifacts"][train["name"]]["blake3"] = other["blake3"]
                if fault.endswith("_and_source"):
                    bad["inputs"]["frames"][0] = bad["inputs"]["frames"][1]
                self.write_json(self.capture_path, bad)
                with patch.object(analysis, "train_head_variance", wraps=analysis.train_head_variance) as variance:
                    self.refusal()
                    variance.assert_not_called()

    def test_ordered_input_frames_must_match_the_staged_arrays(self):
        self.use_two_case_campaign()
        document = self.read_json(self.capture_path)
        for fault in ("count", "order", "missing", "bytes", "row_bytes", "type", "shape", "bool_axis", "dtype"):
            with self.subTest(fault=fault):
                bad = copy.deepcopy(document)
                sources = bad["inputs"]["frames"]
                if fault == "count":
                    sources.pop()
                elif fault == "order":
                    sources[4], sources[5] = sources[5], sources[4]
                elif fault == "missing":
                    bad["inputs"].pop("frames")
                elif fault == "bytes":
                    sources[-1]["bytes"] += 1
                elif fault == "row_bytes":
                    bad["rows"][0]["frames"].pop("bytes")
                elif fault == "type":
                    sources[0]["bytes"] = float(sources[0]["bytes"])
                elif fault == "shape":
                    sources[0]["shape"].reverse()
                elif fault == "bool_axis":
                    sources[0]["shape"][0] = True
                else:
                    sources[0]["dtype"] = "<f4"
                self.write_json(self.capture_path, bad)
                self.refusal()

    def test_unselected_frames_are_authenticated_and_rechecked_before_publication(self):
        self.use_two_case_campaign()
        document = self.read_json(self.capture_path)
        frames = [row["frames"]["name"] for row in document["rows"]]
        sidecar = self.capture_path.parent / (frames[0] + ".mark.json")
        mark = self.read_json(sidecar)
        mark["private_namespaces"].append("training-window-only")
        self.write_json(sidecar, mark)
        report = self.analyze()
        self.assertIn("training-window-only", report["mark"]["private_namespaces"])
        self.assertTrue(set(frames) <= set(report["authenticated_artifacts"]["capture"]))
        size = sum(item["bytes"] for item in report["inputs"].values())
        size += sum(item["bytes"] for group in report["authenticated_artifacts"].values() for item in group.values())
        self.assertEqual(self.analyze(input_quota_bytes=size)["heads"], report["heads"])
        self.refusal(input_quota_bytes=size - 1)
        original = analysis.compare_effects
        changed = False

        def replace_training_frame(*args, **kwargs):
            nonlocal changed
            result = original(*args, **kwargs)
            if not changed:
                root = self.capture_path.parent
                (root / frames[0]).write_bytes((root / frames[4]).read_bytes())
                changed = True
            return result

        with patch.object(analysis, "compare_effects", side_effect=replace_training_frame):
            self.refusal()
        self.assertTrue(changed)

    def test_absent_dose_and_invalid_analysis_settings_refuse(self):
        for settings in ({"alpha": .5}, {"effect_floor": 0.}, {"effect_floor": float("nan")},
                         {"pairing_unit": "independent-clips"}, {"aa_arm": 3}):
            with self.subTest(settings=settings):
                self.refusal(**settings)

    def test_pooled_reprobe_fixed_ridge_recovers_baseline_and_erased_analytic_scores(self):
        report = self.analyze(reprobe_ridge_alpha=0.)
        reprobe = report["pooled_reprobe"]
        self.assertEqual(reprobe["schema"], "frob.wm.pooled-reprobe/1")
        self.assertEqual(reprobe["settings"]["ridge_alpha"], 0.)
        self.assertFalse(reprobe["settings"]["validation_selection_performed"])
        self.assertEqual(reprobe["heldout_capture_rows"], list(range(4, 16)))
        self.assertEqual(reprobe["baseline"]["effective_rank"], 2)
        self.assertEqual(reprobe["erased"]["effective_rank"], 1)
        baseline = reprobe["baseline"]["targets"][0]
        self.assertAlmostEqual(baseline["r2"], 1., places=11)
        self.assertLess(baseline["rmse"], 1e-10)
        self.assertIsNone(baseline["r2_unavailable_reason"])
        captured = self.read_json(self.capture_path)
        targets = np.load(self.capture_path.parent / captured["targets"]["name"], allow_pickle=False)[4:16, 0]
        expected_rmse = float(np.sqrt(np.mean(targets ** 2)))
        expected_r2 = float(1 - np.sum(targets ** 2) / np.sum((targets - targets.mean()) ** 2))
        erased = reprobe["erased"]["targets"][0]
        np.testing.assert_allclose([erased["rmse"], erased["r2"]], [expected_rmse, expected_r2], rtol=1e-11, atol=1e-10)
        self.assertIsNone(erased["r2_unavailable_reason"])
        controls = self.read_json(self.fit_path.parent / "control-arms.json")["arms"]
        self.assertEqual([arm["name"] for arm in reprobe["random_controls"]], [arm["name"] for arm in controls])
        self.assertEqual(len(reprobe["random_controls"]), 3)
        for arm in reprobe["random_controls"]:
            self.assertEqual(arm["effective_rank"], 1)
            self.assertEqual(len(arm["targets"]), 1)
            self.assertTrue(np.isfinite(arm["targets"][0]["r2"]))
            self.assertGreaterEqual(arm["targets"][0]["rmse"], 0.)
        self.assertFalse(reprobe["shuffle"]["available"])
        self.assertEqual(reprobe["shuffle"]["reason"], "no_group_permutation_supplied")
        self.assertIsNone(reprobe["null"])
        self.assertEqual(reprobe["checks"][0]["status"], "unavailable")
        self.assertIsNone(reprobe["checks"][0]["passed"])
        self.assertFalse(reprobe["token_level_erasure_verified"])
        self.assertIsNone(report["causal_use_verdict"])

    def test_pooled_reprobe_transports_explicit_training_group_shuffle(self):
        mapping = {"train-a": "train-b", "train-b": "train-a"}
        report = self.analyze(reprobe_ridge_alpha=0., reprobe_shuffle_groups=mapping)
        reprobe = report["pooled_reprobe"]
        self.assertTrue(reprobe["shuffle"]["available"])
        self.assertEqual(reprobe["shuffle"]["group_mapping"], mapping)
        self.assertEqual(reprobe["shuffle"]["row_permutation"], [2, 3, 0, 1])
        self.assertEqual(reprobe["shuffle"]["moved_groups"], 2)
        self.assertEqual(reprobe["shuffle"]["changed_target_columns"], [True])
        captured = self.read_json(self.capture_path)
        latents = np.load(self.capture_path.parent / captured["latents"]["name"], allow_pickle=False)[4:16]
        targets = np.load(self.capture_path.parent / captured["targets"]["name"], allow_pickle=False)[4:16, 0]
        # Moving the two training groups exchanges y=.5*x0+x1 for the exact
        # shuffled-label regression y=.5*x0-x1, without shuffling held-out rows.
        predictions = .5 * latents[:, 0] - latents[:, 1]
        errors = predictions - targets
        expected_rmse = float(np.sqrt(np.mean(errors ** 2)))
        expected_r2 = float(1 - np.sum(errors ** 2) / np.sum((targets - targets.mean()) ** 2))
        null = reprobe["null"]["targets"][0]
        np.testing.assert_allclose([null["rmse"], null["r2"]], [expected_rmse, expected_r2], rtol=1e-11, atol=1e-10)
        self.assertEqual(reprobe["null"]["effective_rank"], 2)
        check = reprobe["checks"][0]
        self.assertTrue(check["null_control_passed"])
        self.assertAlmostEqual(check["threshold"], expected_r2 + .02, places=10)
        self.assertEqual(check["passed"], reprobe["erased"]["targets"][0]["r2"] <= check["threshold"])
        self.assertFalse(reprobe["shuffle_exchangeability_attested"])
        self.assertIsNone(report["causal_use_verdict"])

    def test_pooled_reprobe_rejects_shuffle_that_uses_heldout_groups(self):
        self.refusal(
            reprobe_ridge_alpha=0.,
            reprobe_shuffle_groups={"train-a": "heldout-00", "train-b": "train-a"},
        )

    def test_pooled_reprobe_refuses_ambiguous_heldout_frame_target_binding(self):
        captured = self.read_json(self.capture_path)
        first, duplicate = captured["rows"][4], captured["rows"][-1]
        self.assertEqual(first["group_id"], duplicate["group_id"])
        targets = np.load(self.capture_path.parent / captured["targets"]["name"], allow_pickle=False)
        self.assertNotEqual(float(targets[4, 0]), float(targets[-1, 0]))
        # Both rows now claim the same held-out frame and group, while the
        # authenticated target matrix still assigns them different labels.
        target = duplicate["frames"]
        payload = (self.capture_path.parent / first["frames"]["name"]).read_bytes()
        (self.capture_path.parent / target["name"]).write_bytes(payload)
        target.update(bytes=len(payload), blake3=capturing.hash_bytes(payload))
        captured["artifacts"][target["name"]].update(target)
        captured["inputs"]["frames"][-1] = captured["inputs"]["frames"][4]
        self.write_json(self.capture_path, captured)
        with patch.object(analysis, "train_head_variance", wraps=analysis.train_head_variance) as normalize:
            with self.assertRaisesRegex(analysis.AnalysisError, "ambiguous captured rows"):
                analysis.analyze_campaign(**self.arguments(reprobe_ridge_alpha=0.))
        self.assertFalse((self.last_out / "analysis.json").exists())
        normalize.assert_not_called()

    def test_pooled_reprobe_cli_accepts_fixed_ridge_and_json_group_mapping(self):
        mapping = {"train-a": "train-b", "train-b": "train-a"}
        out = self.destination("reprobe-cli")
        arguments = [
            "--capture", str(self.capture_path), "--fit-bundle", str(self.fit_path),
            "--campaign", str(self.campaign_path), "--out-dir", str(out),
            "--mark", "public", "--alpha", "1", "--effect-floor", str(self.effect_floor),
            "--reprobe-ridge-alpha", "0", "--reprobe-shuffle-groups", json.dumps(mapping),
        ]
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = analysis.main(arguments)
        self.assertEqual(result, 0, stderr.getvalue())
        self.assertEqual(json.loads(stdout.getvalue())["cases"], 12)
        report = self.read_json(out / "analysis.json")
        self.assertEqual(report["pooled_reprobe"]["settings"]["ridge_alpha"], 0.)
        self.assertEqual(report["pooled_reprobe"]["shuffle"]["group_mapping"], mapping)
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            with self.assertRaises(SystemExit) as stopped:
                analysis.main(["--help"])
        self.assertEqual(stopped.exception.code, 0)
        self.assertIn("--reprobe-ridge-alpha", stdout.getvalue())
        self.assertIn("--reprobe-shuffle-groups", stdout.getvalue())

    def test_cli_success_help_and_structured_refusal(self):
        out = self.destination("cli-analysis")
        arguments = [
            "--capture", str(self.capture_path), "--fit-bundle", str(self.fit_path),
            "--campaign", str(self.campaign_path), "--out-dir", str(out),
            "--mark", "public", "--alpha", "1", "--effect-floor", str(self.effect_floor),
        ]
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = analysis.main(arguments)
        self.assertEqual(result, 0, stderr.getvalue())
        self.assertEqual(json.loads(stdout.getvalue())["cases"], 12)
        self.assertTrue((out / "analysis.json").is_file())
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            with self.assertRaises(SystemExit) as stopped:
                analysis.main(["--help"])
        self.assertEqual(stopped.exception.code, 0)
        self.assertIn("--effect-floor", stdout.getvalue())
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            result = analysis.main(["--secret-path=/private/do-not-disclose"])
        self.assertEqual(result, 2)
        self.assertEqual(json.loads(stderr.getvalue())["status"], "refused")
        self.assertNotIn("/private/do-not-disclose", stderr.getvalue())

    def diagnostic_settings(self, **changes):
        settings = {
            "reprobe_ridge_alpha": 0., "reprobe_shuffle_groups": {"train-a": "train-b", "train-b": "train-a"},
            "activation_atol": 1e-10, "activation_rtol": 1e-10,
            "token_sample_size": 1, "token_seed": 31, "manifold_covariance_ridge": .25,
        }
        settings.update(changes)
        return settings

    def rewrite_array_and_descriptors(self, report_path, name, values):
        """Keep byte claims truthful while planting a semantic inconsistency."""
        path = report_path.parent / name
        np.save(path, np.asarray(values), allow_pickle=False)
        identity = {"blake3": capturing.hash_bytes(path.read_bytes()), "bytes": path.stat().st_size}
        document = self.read_json(report_path)

        def update(value):
            if isinstance(value, dict):
                if value.get("name") == name and "blake3" in value:
                    value.update(identity)
                for child in value.values():
                    update(child)
            elif isinstance(value, list):
                for child in value:
                    update(child)

        update(document)
        self.write_json(report_path, document)

    def test_activation_token_and_manifold_diagnostics_use_retained_arrays(self):
        report = self.analyze(**self.diagnostic_settings())
        self.assertTrue(report["checks"]["edited_checkpoint_taps_verified"])
        self.assertFalse(report["checks"]["token_level_erasure_verified"])
        self.assertEqual(report["activation_checks"]["schema"], "frob.wm.activation-checks/1")
        probe = report["pooled_reprobe"]
        self.assertTrue(probe["edited_checkpoint_taps_verified"])
        self.assertTrue(probe["settings"]["observed_heldout_erasure_parity_verified"])
        self.assertEqual(probe["settings"]["primary_heldout_erasure_source"], "authenticated_retained_edited_taps")
        token = report["token_reprobe"]
        self.assertEqual(token["selection"]["positions"], [0])
        self.assertEqual(token["selection"]["seed"], "31")
        self.assertEqual(token["heldout_capture_rows"], list(range(4, 16)))
        self.assertEqual(token["heldout_source"], "authenticated_retained_edited_taps")
        self.assertTrue(token["edited_checkpoint_taps_verified"])
        self.assertFalse(token["token_level_erasure_verified"])
        manifold = report["manifold"]
        self.assertEqual(manifold["sample_counts"], {"natural_heldout": 13, "edited_heldout": 48})
        self.assertEqual(manifold["calibration"]["capture_rows"], list(range(4, 17)))
        self.assertEqual(manifold["fit"]["training_rows"], 4)
        np.testing.assert_allclose(manifold["fit"]["mean"], [0., 0.], atol=0, rtol=0)
        np.testing.assert_allclose(manifold["fit"]["covariance_eigenvalues"], [1., 4.], atol=1e-12, rtol=0)
        masks = np.asarray([arm["in_domain"] for arm in manifold["arms"]])
        expected = np.all(masks, axis=0)
        self.assertEqual(manifold["common_subset"]["case_mask"], expected.tolist())
        indices = np.flatnonzero(expected).tolist()
        for result in report["heads"].values():
            filtered = result["in_domain_comparison"]
            if indices:
                original = result["comparison"]["effects"]
                self.assertEqual(filtered["effects"]["primary"], [original["primary"][index] for index in indices])
                self.assertEqual(filtered["effects"]["random"], [original["random"][index] for index in indices])
            else:
                self.assertIsNone(filtered)
        self.assertIsNone(report["causal_use_verdict"])
        self.assertFalse(any(report["authorization"].values()))

    def test_wrong_edited_tap_with_truthful_digest_refuses_before_head_effects(self):
        campaign = self.read_json(self.campaign_path)
        response = campaign["cases"][0]["observations"][-1]["response"]
        descriptor = next(item for item in response["outputs"] if item["name"].endswith(".hidden.npy"))
        array = np.load(self.campaign_path.parent / descriptor["name"], allow_pickle=False)
        self.rewrite_array_and_descriptors(self.campaign_path, descriptor["name"], array + .25)
        with patch.object(analysis, "train_head_variance", wraps=analysis.train_head_variance) as normalize:
            self.refusal(**self.diagnostic_settings())
        normalize.assert_not_called()

    def test_raw_training_tokens_must_match_the_pooled_fitting_representation(self):
        captured = self.read_json(self.capture_path)
        descriptor = captured["rows"][0]["tap"]
        array = np.load(self.capture_path.parent / descriptor["name"], allow_pickle=False)
        self.rewrite_array_and_descriptors(self.capture_path, descriptor["name"], array + .5)
        with patch.object(analysis, "train_head_variance", wraps=analysis.train_head_variance) as normalize:
            self.refusal(**self.diagnostic_settings())
        normalize.assert_not_called()

    def test_manifold_common_subset_preserves_groups_and_empty_results(self):
        captured = self.read_json(self.capture_path)
        campaign = self.run_campaign(rows=captured["rows"][4:])
        classifier = analysis.assess_manifold
        # Control only the geometric classification. Array authentication,
        # real head effects and grouped paired statistics still run unchanged.
        for retained in ([0, 1, 12], []):
            def classify(*args, **kwargs):
                result = classifier(*args, **kwargs)
                mask = np.ones((13, 4), dtype=bool)
                for index in range(13):
                    if index not in retained:
                        mask[index, 2] = False  # A random arm alone can exclude a case.
                result["edited_in_domain"] = mask.reshape(-1).tolist()
                result["edited_outliers"] = (~mask).reshape(-1).tolist()
                result["outlier_count"] = int(np.count_nonzero(~mask))
                result["outlier_fraction"] = float(np.mean(~mask))
                return result

            with self.subTest(retained=retained), patch.object(analysis, "assess_manifold", side_effect=classify):
                report = self.analyze(campaign=campaign, activation_atol=1e-10, activation_rtol=1e-10,
                                      manifold_covariance_ridge=.25)
            self.assertEqual(report["manifold"]["common_subset"]["case_indices"], retained)
            self.assertEqual(report["manifold"]["common_subset"]["group_count"], 2 if retained else 0)
            for result in report["heads"].values():
                self.assertEqual(result["comparison"]["pairing"]["case_count"], 13)
                filtered = result["in_domain_comparison"]
                if retained:
                    effects = result["comparison"]["effects"]
                    expected = analysis.compare_effects(
                        [effects["primary"][index] for index in retained],
                        [effects["random"][index] for index in retained], effect_floor=self.effect_floor,
                        group_ids=[report["cases"][index]["group_id"] for index in retained], pairing_unit="group",
                    )
                    self.assertEqual(filtered, expected)
                    self.assertEqual(filtered["pairing"]["unit_sizes"], [2, 1])
                    self.assertIsNone(filtered["bounds"])
                    self.assertEqual(filtered["bounds_unavailable_reason"], "fewer_than_ten_inference_units")
                else:
                    self.assertIsNone(filtered)
                    self.assertEqual(result["in_domain_comparison_unavailable_reason"], "no_cases_in_common_in_domain_subset")

    def test_activation_settings_require_explicit_bounded_tolerances(self):
        invalid = [
            {"activation_atol": 1e-6}, {"activation_rtol": 1e-6},
            {"activation_atol": -.1, "activation_rtol": 0.},
            {"activation_atol": float("nan"), "activation_rtol": 0.},
            {"activation_atol": True, "activation_rtol": 0.},
            {"manifold_covariance_ridge": .25},
            {"activation_atol": 0., "activation_rtol": 0., "manifold_covariance_ridge": 0.},
            {"activation_atol": 0., "activation_rtol": 0., "token_sample_size": 1},
            self.diagnostic_settings(token_sample_size=65), self.diagnostic_settings(token_sample_size=True),
            self.diagnostic_settings(token_seed=-1), self.diagnostic_settings(token_seed=2**64),
            self.diagnostic_settings(token_seed=True),
        ]
        for settings in invalid:
            with self.subTest(settings=settings):
                self.refusal(**settings)

    def test_activation_diagnostics_cli_exposes_all_numerical_choices(self):
        out = self.destination("diagnostic-cli")
        arguments = [
            "--capture", str(self.capture_path), "--fit-bundle", str(self.fit_path),
            "--campaign", str(self.campaign_path), "--out-dir", str(out),
            "--mark", "public", "--alpha", "1", "--effect-floor", str(self.effect_floor),
            "--reprobe-ridge-alpha", "0", "--activation-atol", "1e-10", "--activation-rtol", "1e-10",
            "--token-sample-size", "1", "--token-seed", "31", "--manifold-covariance-ridge", ".25",
        ]
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = analysis.main(arguments)
        self.assertEqual(result, 0, stderr.getvalue())
        report = self.read_json(out / "analysis.json")
        self.assertEqual(report["settings"]["token_seed"], "31")
        self.assertEqual(report["settings"]["token_sample_size"], 1)
        self.assertEqual(report["settings"]["manifold_covariance_ridge"], .25)
        self.assertTrue(report["checks"]["edited_checkpoint_taps_verified"])
        self.assertEqual(report["token_reprobe"]["status"], "inconclusive")
        self.assertIsNone(report["token_reprobe"]["sampled_erasure_passed"])

    def test_default_leace_analysis_verifies_zero_factor_baseline_tap_and_sidecar_lineage(self):
        # 1. Propagate private/licence lineage placed on zero_u.npy and baseline tap sidecars
        #    even when activation_atol/activation_rtol are omitted (default LEACE mode).
        zero_path = self.campaign_path.parent / "zero_u.npy"
        doc = self.read_json(self.campaign_path)
        tap_name = doc["cases"][0]["baseline"]["job_id"] + "." + doc["configuration"]["tap"].replace("/", "_") + ".npy"
        base_tap_path = self.campaign_path.parent / tap_name
        zero_mark = Path(str(zero_path) + ".mark.json")
        tap_mark = Path(str(base_tap_path) + ".mark.json")
        orig_zero_mark = zero_mark.read_bytes() if zero_mark.exists() else None
        orig_tap_mark = tap_mark.read_bytes() if tap_mark.exists() else None
        try:
            zero_mark.write_text(json.dumps({
                "schema": analysis.MARK_SCHEMA, "private_namespaces": ["zero-ns"], "licences": ["Zero-Lic"],
            }), encoding="utf-8")
            tap_mark.write_text(json.dumps({
                "schema": analysis.MARK_SCHEMA, "private_namespaces": ["tap-ns"], "licences": ["Tap-Lic"],
            }), encoding="utf-8")
            marked = self.analyze()
            self.assertIn("zero-ns", marked["mark"]["private_namespaces"])
            self.assertIn("tap-ns", marked["mark"]["private_namespaces"])
            self.assertIn("Zero-Lic", marked["mark"]["licences"])
            self.assertIn("Tap-Lic", marked["mark"]["licences"])
        finally:
            if orig_zero_mark is not None:
                zero_mark.write_bytes(orig_zero_mark)
            elif zero_mark.exists():
                zero_mark.unlink()
            if orig_tap_mark is not None:
                tap_mark.write_bytes(orig_tap_mark)
            elif tap_mark.exists():
                tap_mark.unlink()

        # 2. Tampering with zero_u.npy (non-zero matrix even with matching digest in report.json)
        #    or corrupting the baseline tap on disk must refuse in default LEACE mode.
        orig_zero = zero_path.read_bytes()
        orig_tap = base_tap_path.read_bytes()
        orig_doc = self.campaign_path.read_bytes()
        try:
            arr = np.load(zero_path, allow_pickle=False)
            nonzero = np.ones_like(arr)
            np.save(zero_path, nonzero, allow_pickle=False)
            raw_nz = zero_path.read_bytes()
            tampered = copy.deepcopy(doc)
            nz_b3 = analysis.hash_bytes(raw_nz)
            for item in tampered["artifacts"]:
                if item["name"] == "zero_u.npy":
                    item["bytes"] = len(raw_nz)
                    item["blake3"] = nz_b3
            tampered["usage"]["retained_array_bytes"] = sum(v["bytes"] for v in tampered["artifacts"])
            self.write_json(self.campaign_path, tampered)
            self.refusal()
        finally:
            zero_path.write_bytes(orig_zero)
            self.campaign_path.write_bytes(orig_doc)

        try:
            base_tap_path.write_bytes(b"corrupt")
            self.refusal()
        finally:
            base_tap_path.write_bytes(orig_tap)


@unittest.skipUnless(np is not None, "optional NumPy is required")
class CheckpointAnalysisTests(unittest.TestCase):
    """Run the offline worker on a tiny model with generated weights and pixels."""

    def test_badas3_campaign_requires_its_observed_head_conditioning_and_sidecars(self):
        from test_nexar_wm_badas3 import BADAS3Model, _tiny_badas3_config, torch

        if BADAS3Model is None:
            self.skipTest("optional BADAS3 and PyTorch packages required")
        temp = tempfile.TemporaryDirectory(prefix="frob-analysis-cpu-")
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        model = root / "tiny"
        with torch.random.fork_rng(devices=[]):
            torch.manual_seed(777)
            BADAS3Model(_tiny_badas3_config()).eval().save_pretrained(model)
        rng = np.random.default_rng(777)
        rows = []
        for i in range(6):
            path = root / f"clip{i}.npy"
            np.save(path, rng.integers(0, 256, (4, 8, 8, 3), dtype=np.uint8).astype("<f4"))
            rows.append({
                "name": f"clip{i}", "group_id": f"group{i}", "target": float(i),
                "frames": {"path": path.name, "blake3": capturing.hash_bytes(path.read_bytes())},
            })
        manifest = root / "capture-inputs.json"
        manifest.write_text(json.dumps({
            "schema": capturing.INPUT_SCHEMA, "tap": "encoder.layer.1", "cases": rows,
            "split": {"train": [row["group_id"] for row in rows[:5]], "heldout": ["group5"]},
        }))
        seed = 2**64 - 1
        captured = capturing.capture_dataset(
            manifest=manifest, model_dir=model, out_dir=root / "capture", mark="synthetic", seed=seed,
        )
        fitting.prepare_factors(manifest=root / "capture/fit-inputs.json", out_dir=root / "fit",
                                mark="synthetic", random_controls=1, ridge_alpha=.01)
        fit = root / "fit/fit.json"
        experiment.run_fitted_campaign(
            fit_bundle=fit, model_dir=model, out_dir=root / "campaign", mark="synthetic",
            cases=[{"name": "heldout", "group_id": "group5",
                    "frames_npy": root / "capture" / captured["rows"][5]["frames"]["name"]}],
            alphas=(1.,), seed=seed,
        )
        path = root / "campaign/report.json"
        args = {"capture": root / "capture/capture.json", "fit_bundle": fit, "campaign": path,
                "mark": "synthetic", "alpha": 1., "effect_floor": 1e-12}
        clean = analysis.analyze_campaign(**args, out_dir=root / "clean")
        self.assertEqual(set(clean["heads"]), {"speed_mps", "risk_prob", "pose_xy", "trajectory_xy"})
        self.assertFalse(any(clean["authorization"].values()))
        # BADAS3 default describe emits explicit tap invocations, enabling end-to-end activation diagnostics.
        act_clean = analysis.analyze_campaign(
            **args, activation_atol=1e-6, activation_rtol=1e-6, out_dir=root / "clean-act",
        )
        self.assertTrue(act_clean["checks"]["edited_checkpoint_taps_verified"])
        original = json.loads(path.read_bytes())
        self.assertEqual(original["description"]["description"]["device"], "cpu")
        for defect in ("source", "sensor", "disable", "support", "missing"):
            with self.subTest(defect=defect):
                doc = copy.deepcopy(original)
                reply = doc["cases"][0]["control_arms"][0]["observations"][0]["response"]
                params = next(r["params"] for r in doc["requests"] if r["job_id"] == reply["job_id"])
                self.assertIs(params["head_sidecars"], True)
                self.assertEqual(reply["speed_source"], "head")
                if defect == "source":
                    reply["speed_source"] = "sensor"
                elif defect == "sensor":
                    params["sensor_speed_mps"] = 10
                elif defect == "disable":
                    params["head_sidecars"] = False
                elif defect == "support":
                    doc["description"]["description"]["head_sidecars"] = False
                else:
                    params.pop("head_sidecars")
                path.write_text(json.dumps(doc))
                with self.assertRaises(analysis.AnalysisError):
                    analysis.analyze_campaign(**args, out_dir=root / defect)
                self.assertFalse((root / defect / "analysis.json").exists())

        # The first sidecar-capable recorder logged the parameters before the
        # transport added its flag. Device and speed-source reporting came later.
        captured["description"].pop("device")
        args["capture"].write_text(json.dumps(captured))
        original["description"]["description"].pop("device")
        for record in original["requests"]:
            record["params"].pop("head_sidecars", None)
        case = original["cases"][0]
        replies = [case["baseline"]]
        for arm in [case, *case["control_arms"]]:
            replies.extend(row["response"] for row in [*arm["observations"], *arm["controls"].values()])
        for reply in replies:
            reply.pop("device")
            reply.pop("speed_source")
        path.write_text(json.dumps(original))
        legacy = analysis.analyze_campaign(**args, out_dir=root / "legacy")
        self.assertEqual(legacy["heads"], clean["heads"])


if __name__ == "__main__":
    unittest.main()

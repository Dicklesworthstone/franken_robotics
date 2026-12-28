"""Fit-to-campaign composition using an explicit nonlinear protocol double."""

import copy
import io
import json
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))

try:
    import numpy as np
    import nexar_wm_fit as fitting
except ImportError:
    np = None

import nexar_wm_interventions as experiment  # noqa: E402
from nexar_wm_fitted import FittedBundle  # noqa: E402
from test_nexar_wm_interventions import LocalClient  # noqa: E402


@unittest.skipUnless(np is not None, "optional NumPy is required")
class FittedCampaignTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="frob-fitted-campaign-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.model = self.root / "checkpoint"
        self.model.mkdir()
        (self.model / "config.json").write_text("{}")
        self.latents = np.array([[3., 2.], [3., 0.], [-1., 2.], [-1., 0.], [5., 9.], [9., -2.]])
        self.targets = np.array([2., 0., 0., -2., 100., -100.])
        for role, array in (("latents", self.latents), ("targets", self.targets),
                            ("base", self.latents[4:5]), ("source", self.latents[5:6])):
            np.save(self.root / (role + ".npy"), array, allow_pickle=False)
        self.manifest = self.root / "input.json"
        self.manifest.write_text(json.dumps({
            "schema": fitting.INPUT_SCHEMA, "tap": "hidden",
            "latents": {"path": "latents.npy", "blake3": experiment.hash_file(self.root / "latents.npy")},
            "targets": {"path": "targets.npy", "blake3": experiment.hash_file(self.root / "targets.npy")},
            "groups": ["train-a", "train-a", "train-b", "train-b", "heldout", "heldout"],
            "split": {"train": ["train-a", "train-b"], "heldout": ["heldout"]},
            "tap_selection": {"output_path": [], "invocation": 0},
            "model_weight_id": "12" * 32,
        }))
        self.client = type("FittedLocalClient", (LocalClient,), {
            "instances": [], "selection": {"output_path": [], "invocation": 0},
        })
        self.patcher = patch.object(experiment, "WorkerClient", self.client)
        self.patcher.start()
        self.addCleanup(self.patcher.stop)
        self.counter = 0
        self.bundle = self.prepare()

    def prepare(self, **changes):
        self.counter += 1
        directory = self.root / f"fit-{self.counter}"
        options = dict(manifest=self.manifest, out_dir=directory, mark="private:training",
                       ridge_alpha=0., random_controls=2, seed=5)
        options.update(changes)
        fitting.prepare_factors(**options)
        return directory / "fit.json"

    def document(self):
        return json.loads(self.bundle.read_text())

    def rewrite(self, document):
        self.bundle.write_text(json.dumps(document))

    def cases(self, *, interchange=False):
        result = {"name": "pair", "group_id": "heldout", "frames_npy": self.root / "base.npy"}
        if interchange:
            result.update(source_group_id="heldout", source_frames_npy=self.root / "source.npy")
        return [result]

    def training_cases(self):
        result = []
        for index, group in enumerate(("train-a", "train-a", "train-b", "train-b")):
            path = self.root / f"train-{index}.npy"
            np.save(path, self.latents[index:index + 1], allow_pickle=False)
            result.append({"name": f"training-{index}", "group_id": group, "frames_npy": path})
        return result

    def run_campaign(self, **changes):
        self.counter += 1
        self.out = self.root / f"campaign-{self.counter}"
        options = dict(fit_bundle=self.bundle, cases=self.cases(), model_dir=self.model,
                       out_dir=self.out, mark="public", alphas=(0., 1.), seed=77)
        options.update(changes)
        return experiment.run_fitted_campaign(**options)

    def assert_no_forward(self):
        self.assertFalse(any(call["job"].startswith("infer") for client in self.client.instances for call in client.calls))

    def assert_no_report(self):
        self.assertFalse((self.out / "report.json").exists())

    def test_leace_bundle_supplies_training_mean_controls_and_private_lineage(self):
        fitted = self.document()
        report = self.run_campaign()
        self.assertEqual(report["fit_bundle"]["report"]["blake3"], experiment.hash_file(self.bundle))
        self.assertEqual(report["fit_bundle"]["method"], "leace")
        self.assertEqual(report["configuration"]["split_role"], "heldout")
        self.assertEqual(report["fit_bundle"]["split_role"], "heldout")
        self.assertTrue(report["fit_bundle"]["declared_heldout_membership_checked"])
        self.assertFalse(report["fit_bundle"]["model_identity_attested"])
        self.assertFalse(report["fit_bundle"]["group_provenance_attested"])
        self.assertEqual(report["fit_bundle"]["declared_model_weight_id"], "12" * 32)
        self.assertEqual(report["configuration"]["seed"], "77")
        self.assertEqual(report["mark"]["private_namespaces"], ["training"])
        case = report["cases"][0]
        self.assertEqual(case["inputs"]["anchor"]["blake3"], fitted["anchor"]["blake3"])
        self.assertEqual(len(case["control_arms"]), 2)
        self.assertTrue(case["controls"]["zero_edit"]["bit_identical"])
        self.assertTrue(case["controls"]["self_anchor"]["allclose"])
        speed = np.load(self.out / case["observations"][-1]["heads"]["speed"]["edited"]["name"])
        np.testing.assert_allclose(speed, -5., atol=1e-12)
        for arm in case["control_arms"]:
            request = next(item for item in report["requests"] if item["job_id"] == ("p00c00d01" if arm["name"] == "random_00" else "p00c01d01"))
            self.assertEqual(request["params"]["edit"]["anchor"], case["inputs"]["anchor"])
        for artifact in report["artifacts"]:
            self.assertEqual(artifact["mark"]["private_namespaces"], ["training"])

    def test_interchange_bundle_uses_heldout_source_and_real_nonlinear_orchestrator(self):
        self.bundle = self.prepare(method="interchange")
        report = self.run_campaign(cases=self.cases(interchange=True))
        case = report["cases"][0]
        self.assertEqual(case["source_group_id"], "heldout")
        final = case["observations"][-1]
        distance = np.load(self.out / final["heads"]["distance"]["edited"]["name"])
        np.testing.assert_allclose(distance, [[-4., 16.], [-8., 32.]], atol=1e-11)
        self.assertEqual(len(self.client.instances), 1)
        self.assertTrue(self.client.instances[0].closed)

    def test_training_unknown_and_missing_source_groups_refuse_before_worker(self):
        for group in ("train-a", "unknown"):
            cases = self.cases()
            cases[0].update(group_id=group, frames_npy=self.root / "missing.npy")
            with self.assertRaisesRegex(experiment.ExperimentError, "held out"):
                self.run_campaign(cases=cases)
            self.assert_no_report()
        self.bundle = self.prepare(method="interchange")
        for group in ("train-b", "unknown", None):
            cases = self.cases(interchange=True)
            if group is None:
                cases[0].pop("source_group_id")
            else:
                cases[0]["source_group_id"] = group
            with self.assertRaises(experiment.ExperimentError):
                self.run_campaign(cases=cases)
            self.assert_no_report()
        self.assertEqual(self.client.instances, [])

    def test_explicit_training_diagnostics_retain_actual_edits_and_readouts(self):
        report = self.run_campaign(cases=self.training_cases(), split_role="train", read_taps=["downstream"])
        self.assertEqual(report["configuration"]["split_role"], "train")
        self.assertEqual(report["fit_bundle"]["split_role"], "train")
        self.assertTrue(report["fit_bundle"]["declared_training_membership_checked"])
        self.assertFalse(report["fit_bundle"]["declared_heldout_membership_checked"])
        self.assertIn("diagnostic inputs only", report["fit_bundle"]["scope"])
        self.assertEqual(report["authorization"], experiment._authorization())
        self.assertEqual([case["group_id"] for case in report["cases"]], ["train-a", "train-a", "train-b", "train-b"])
        document = self.document()
        factors = {role: np.load(self.bundle.parent / document["primary"][role]["name"], allow_pickle=False)
                   for role in ("u", "v")}
        anchor = np.load(self.bundle.parent / document["anchor"]["name"], allow_pickle=False)
        for index, case in enumerate(report["cases"]):
            response = case["observations"][-1]["response"]
            expected = self.latents[index:index + 1] - ((self.latents[index:index + 1] - anchor) @ factors["v"]) @ factors["u"].T
            for tap, values in (("hidden", expected), ("downstream", expected * np.array([2., 3.]))):
                descriptor = next(item for item in response["outputs"] if item["name"] == response["job_id"] + "." + tap + ".npy")
                self.assertEqual(experiment.hash_file(self.out / descriptor["name"]), descriptor["blake3"])
                np.testing.assert_allclose(np.load(self.out / descriptor["name"], allow_pickle=False), values, atol=1e-12)
            self.assertTrue(case["controls"]["zero_edit"]["bit_identical"])
            self.assertTrue(case["controls"]["self_anchor"]["allclose"])
            self.assertEqual(len(case["control_arms"]), 2)
        persisted = json.loads((self.out / "report.json").read_text())
        self.assertEqual(persisted["fit_bundle"], report["fit_bundle"])

    def test_training_diagnostics_reject_heldout_unknown_and_mixed_groups_before_worker(self):
        for group in ("heldout", "unknown"):
            cases = self.training_cases()
            cases[-1]["group_id"] = group
            with self.assertRaisesRegex(experiment.ExperimentError, "training split"):
                self.run_campaign(cases=cases, split_role="train")
            self.assert_no_report()
        with self.assertRaisesRegex(experiment.ExperimentError, "held out"):
            self.run_campaign(cases=self.training_cases())
        self.assertEqual(self.client.instances, [])

    def test_training_diagnostics_require_leace_and_explicit_valid_split_role(self):
        for role in (None, "", "training", "train ", True, [], 0):
            with self.subTest(role=role), self.assertRaisesRegex(experiment.ExperimentError, "split_role"):
                self.run_campaign(cases=self.training_cases(), split_role=role)
            self.assert_no_report()
        self.bundle = self.prepare(method="interchange")
        with self.assertRaisesRegex(experiment.ExperimentError, "require LEACE"):
            self.run_campaign(cases=self.cases(interchange=True), split_role="train")
        self.assert_no_report()
        self.assertEqual(self.client.instances, [])

    def test_split_role_is_explicit_per_call_and_cannot_change_the_heldout_default(self):
        fitted = FittedBundle(self.bundle, mark="public", deadline=time.monotonic() + 60,
                              byte_quota=experiment.DEFAULT_TOTAL_OUTPUT_QUOTA_BYTES)
        cases = self.training_cases()
        fitted.cases(cases, split_role="train")
        self.assertEqual(fitted.provenance(split_role="train")["split_role"], "train")
        self.assertEqual(fitted.provenance()["split_role"], "heldout")
        with self.assertRaisesRegex(experiment.ExperimentError, "held out"):
            fitted.cases(cases)
        heldout, _ = fitted.cases(self.cases())
        self.assertEqual(heldout[0]["group_id"], "heldout")

    def test_training_cli_records_role_with_relative_case_paths(self):
        cases = self.root / "training-cases.json"
        values = self.training_cases()
        cases.write_text(json.dumps({"schema": experiment.CASES_SCHEMA, "cases": [
            {**case, "frames_npy": Path(case["frames_npy"]).name} for case in values
        ]}))
        destination = self.root / "training-cli-result"
        args = ["--model-dir", str(self.model), "--fit-bundle", str(self.bundle),
                "--cases", str(cases), "--out-dir", str(destination), "--mark", "public",
                "--split-role", "train", "--alphas", "0,1", "--read-tap", "downstream"]
        with patch("sys.stdout", new_callable=io.StringIO) as output:
            self.assertEqual(experiment.main(args), 0)
        self.assertEqual(json.loads(output.getvalue())["cases"], 4)
        report = json.loads((destination / "report.json").read_text())
        self.assertEqual(report["configuration"]["split_role"], "train")
        self.assertEqual(report["fit_bundle"]["split_role"], "train")
        self.assertFalse(report["fit_bundle"]["declared_heldout_membership_checked"])

    def test_zero_control_bundle_runs_without_a_control_manifest(self):
        self.bundle = self.prepare(random_controls=0)
        report = self.run_campaign()
        self.assertNotIn("control_arms", report["cases"][0])
        self.assertNotIn("control_manifest", report["configuration"])
        self.assertEqual(len(report["measurements"]), 4)

    def test_every_fitted_artifact_is_authenticated_before_worker(self):
        for name in ("u.npy", "v.npy", "anchor.npy", "scale.npy", "control-arms.json", "random_00_u.npy"):
            with self.subTest(name=name):
                path = self.bundle.parent / name
                original = path.read_bytes()
                path.write_bytes(original + b"changed")
                try:
                    with self.assertRaises((experiment.ExperimentError, experiment.ClientError)):
                        self.run_campaign()
                    self.assert_no_report()
                finally:
                    path.write_bytes(original)
        self.assertEqual(self.client.instances, [])

    def test_traversal_symlink_and_inventory_substitution_refuse(self):
        original = self.document()
        for replacement in ("../u.npy", "/tmp/u.npy", "ghost.npy"):
            document = copy.deepcopy(original)
            document["primary"]["u"]["name"] = replacement
            self.rewrite(document)
            with self.assertRaises(experiment.ExperimentError):
                self.run_campaign()
        self.rewrite(original)
        alias = self.bundle.parent / "linked.npy"
        alias.symlink_to(self.bundle.parent / "u.npy")
        document = copy.deepcopy(original)
        descriptor = document["artifacts"].pop("u.npy")
        descriptor["name"] = "linked.npy"
        document["artifacts"]["linked.npy"] = descriptor
        document["primary"]["u"] = dict(descriptor)
        self.rewrite(document)
        with self.assertRaises((experiment.ExperimentError, experiment.ClientError)):
            self.run_campaign()
        self.assertEqual(self.client.instances, [])

    def test_rank_split_and_authorization_corruption_refuse(self):
        original = self.document()
        documents = []
        rank = copy.deepcopy(original)
        rank["rank"] = 2
        documents.append(rank)
        split = copy.deepcopy(original)
        split["split"]["train_rows"] = [0, 1, 2, 4]
        documents.append(split)
        authorization = copy.deepcopy(original)
        authorization["authorization"]["execution_authorized"] = 0
        documents.append(authorization)
        for document in documents:
            with self.subTest(document=document):
                self.rewrite(document)
                with self.assertRaises(experiment.ExperimentError):
                    self.run_campaign()
        self.assertEqual(self.client.instances, [])

    def test_declared_selectors_distinguish_absent_empty_path_and_zero(self):
        for actual in ({}, {"output_path": [0], "invocation": 0}, {"output_path": [], "invocation": 1}):
            self.client.selection = actual
            with self.assertRaisesRegex(experiment.ExperimentError, "selection"):
                self.run_campaign()
            self.assert_no_forward()
        document = self.document()
        document["declared_tap_selection"] = {}
        self.rewrite(document)
        self.client.selection = {"invocation": 0}
        with self.assertRaisesRegex(experiment.ExperimentError, "selection"):
            self.run_campaign()
        document["declared_tap_selection"] = None
        self.rewrite(document)
        report = self.run_campaign()
        self.assertIsNone(report["fit_bundle"]["declared_tap_selection"])

    def test_internal_fit_mark_survives_public_or_absent_sidecars(self):
        self.bundle = self.prepare(mark="public")
        document = self.document()
        document["mark"]["private_namespaces"] = ["internal-private"]
        document["mark"]["licences"] = ["internal-license"]
        self.rewrite(document)
        report = self.run_campaign()
        self.assertEqual(report["mark"]["private_namespaces"], ["internal-private"])
        self.assertEqual(report["mark"]["licences"], ["internal-license"])
        for item in report["artifacts"]:
            sidecar = json.loads((self.out / (item["name"] + ".mark.json")).read_text())
            self.assertEqual(sidecar["private_namespaces"], ["internal-private"])

    def test_factor_staging_consumes_immutable_snapshot_and_rejects_drift(self):
        original_u = np.load(self.bundle.parent / "u.npy")
        real_stage = self.client.stage_array
        seen = []

        def stage(client, name, array):
            if name == "u.npy":
                seen.append(np.array_equal(array, original_u))
                np.save(self.bundle.parent / "u.npy", original_u + 1., allow_pickle=False)
            return real_stage(client, name, array)

        with patch.object(self.client, "stage_array", stage):
            with self.assertRaisesRegex(experiment.ExperimentError, "changed"):
                self.run_campaign()
        self.assertEqual(seen, [True])
        self.assert_no_forward()
        self.assert_no_report()

    def test_fit_report_and_lineage_drift_during_worker_refuse_publication(self):
        self.client.mutate_case_manifest = self.bundle
        with self.assertRaisesRegex(experiment.ExperimentError, "fit report changed"):
            self.run_campaign()
        self.assert_no_report()
        self.client.mutate_case_manifest = None
        self.bundle = self.prepare()
        real_request = self.client.request

        def request(client, job, job_id, **kwargs):
            result = real_request(client, job, job_id, **kwargs)
            if job == "shutdown":
                (self.bundle.parent / "fit.json.mark.json").write_text(json.dumps({
                    "schema": experiment.MARK_SCHEMA, "private_namespaces": ["late-private"], "licences": [],
                }))
            return result

        with patch.object(self.client, "request", request):
            with self.assertRaisesRegex(experiment.ExperimentError, "lineage changed"):
                self.run_campaign()
        self.assert_no_report()

    def test_change_during_report_serialization_cannot_publish(self):
        real_encode = json.JSONEncoder.iterencode

        def encode(encoder, document, *args, **kwargs):
            yield from real_encode(encoder, document, *args, **kwargs)
            if isinstance(document, dict) and "fit_bundle" in document:
                with (self.bundle.parent / "v.npy").open("ab") as handle:
                    handle.write(b"late change")

        with patch.object(json.JSONEncoder, "iterencode", encode):
            with self.assertRaises((experiment.ExperimentError, experiment.ClientError)):
                self.run_campaign()
        self.assert_no_report()

    def test_fit_report_supports_its_eight_mebibyte_metadata_contract(self):
        document = self.document()
        document["padding"] = " " * (1024 * 1024 + 1)
        self.rewrite(document)
        report = self.run_campaign()
        self.assertEqual(report["fit_bundle"]["report"]["bytes"], self.bundle.stat().st_size)

    def test_bundle_budget_and_method_override_refuse_before_worker(self):
        with self.assertRaisesRegex(experiment.ExperimentError, "quota"):
            self.run_campaign(total_output_quota_bytes=1000)
        cases = self.cases()
        cases[0]["anchor"] = self.root / "source.npy"
        with self.assertRaisesRegex(experiment.ExperimentError, "manual anchors"):
            self.run_campaign(cases=cases)
        self.assertEqual(self.client.instances, [])

    def test_case_manifest_relative_paths_and_cli_use_fitted_campaign(self):
        cases = self.root / "cases.json"
        cases.write_text(json.dumps({"schema": experiment.CASES_SCHEMA, "cases": [{
            "name": "cli", "group_id": "heldout", "frames_npy": "base.npy",
        }]}))
        destination = self.root / "cli-result"
        args = ["--model-dir", str(self.model), "--fit-bundle", str(self.bundle),
                "--cases", str(cases), "--out-dir", str(destination), "--mark", "public", "--alphas", "0,1"]
        with patch("sys.stdout", new_callable=io.StringIO) as output:
            result = experiment.main(args)
        self.assertEqual(result, 0)
        self.assertEqual(json.loads(output.getvalue())["cases"], 1)
        report = json.loads((destination / "report.json").read_text())
        self.assertEqual(report["configuration"]["case_manifest"]["blake3"], experiment.hash_file(cases))
        with patch("sys.stderr", new_callable=io.StringIO):
            with self.assertRaises(SystemExit) as refused:
                experiment.main(args + ["--u", "manual.npy"])
        self.assertEqual(refused.exception.code, 2)

    def test_dot_control_arm_name_in_fitted_manifest_is_refused(self):
        doc = self.document()
        ctrl_path = self.bundle.parent / doc["control_arms"]["name"]
        ctrl_doc = json.loads(ctrl_path.read_text())
        ctrl_doc["arms"][0]["name"] = "."
        raw = json.dumps(ctrl_doc).encode("utf-8")
        ctrl_path.write_bytes(raw)
        digest = experiment.hash_bytes(raw)
        doc["control_arms"]["bytes"] = len(raw)
        doc["control_arms"]["blake3"] = digest
        doc["artifacts"][ctrl_path.name]["bytes"] = len(raw)
        doc["artifacts"][ctrl_path.name]["blake3"] = digest
        self.rewrite(doc)
        with self.assertRaisesRegex(experiment.ExperimentError, "control-arm name"):
            self.run_campaign()
        self.assert_no_report()


if __name__ == "__main__":
    unittest.main()

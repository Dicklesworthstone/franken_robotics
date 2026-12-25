"""Train/held-out separation, authenticated factor bundles and CLI usability."""

import copy
import itertools
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))
import nexar_wm_fit as fitting  # noqa: E402
import nexar_wm_interventions as experiment  # noqa: E402
from nexar_wm_client import hash_file  # noqa: E402

try:
    import numpy as np
except ImportError:
    np = None


@unittest.skipIf(np is None, "NumPy is required for factor preparation")
class FactorPreparationTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="frob-fit-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.manifest = self.root / "inputs.json"
        self.out = self.root / "fitted"
        self.latents = np.array([[3., 2.], [3., 0.], [-1., 2.], [-1., 0.], [5., 9.], [9., -2.]])
        self.targets = np.array([2., 0., 0., -2., 4., 8.])
        self.document = {
            "schema": fitting.INPUT_SCHEMA, "tap": "hidden",
            "tap_selection": {"output_path": [], "invocation": 0},
            "model_weight_id": "12" * 32,
            "groups": ["train-a", "train-a", "train-b", "train-b", "heldout", "heldout"],
            "split": {"train": ["train-a", "train-b"], "heldout": ["heldout"]},
        }
        self.write_arrays()

    def write_manifest(self):
        self.manifest.write_text(json.dumps(self.document), encoding="utf-8")

    def write_arrays(self):
        for role, array in (("latents", self.latents), ("targets", self.targets)):
            path = self.root / (role + ".npy")
            with path.open("wb") as handle:
                np.save(handle, array, allow_pickle=False)
            self.document[role] = {"path": path.name, "blake3": hash_file(path)}
        self.write_manifest()

    def run_fit(self, **overrides):
        options = dict(manifest=self.manifest, out_dir=self.out, mark="synthetic",
                       ridge_alpha=0., random_controls=2, seed=5)
        options.update(overrides)
        return fitting.prepare_factors(**options)

    def read_array(self, name, directory=None):
        return np.load((directory or self.out) / name, allow_pickle=False)

    def assert_no_report(self, directory=None):
        self.assertFalse(((directory or self.out) / "fit.json").exists())

    def test_bundle_recovers_raw_known_answer_and_campaign_manifest(self):
        report = self.run_fit()
        np.testing.assert_allclose(self.read_array("anchor.npy"), [1., 1.], atol=1e-14)
        retained = np.eye(2) - self.read_array("u.npy") @ self.read_array("v.npy").T
        np.testing.assert_allclose(retained, [[.5, -1.], [-.25, .5]], atol=1e-14)
        self.assertEqual(report["rank"], 1)
        self.assertEqual(report["split"]["train_rows"], [0, 1, 2, 3])
        self.assertEqual(report["split"]["heldout_rows"], [4, 5])
        self.assertEqual(report["declared_tap_selection"], {"output_path": [], "invocation": 0})
        self.assertEqual(report["declared_model_weight_id"], "12" * 32)
        self.assertFalse(report["model_identity_attested"])
        self.assertFalse(report["group_provenance_attested"])
        self.assertTrue(all(value is False for value in report["authorization"].values()))
        self.assertEqual(report, json.loads((self.out / "fit.json").read_text()))
        arms, manifest = experiment._control_specs(self.out / "control-arms.json")
        self.assertEqual(len(arms), 2)
        self.assertEqual(manifest["blake3"], report["control_arms"]["blake3"])
        for descriptor in report["artifacts"].values():
            path = self.out / descriptor["name"]
            self.assertEqual(hash_file(path), descriptor["blake3"])
            self.assertEqual(path.stat().st_size, descriptor["bytes"])

    def test_heldout_mutation_cannot_change_any_fitted_array(self):
        first = self.run_fit()
        self.latents[4:] = [[1e60, -1e60], [2e60, 3e60]]
        self.targets[4:] = [1e80, -1e80]
        self.write_arrays()
        other = self.root / "changed-heldout"
        second = self.run_fit(out_dir=other)
        for name in first["artifacts"]:
            if name.endswith(".npy"):
                self.assertEqual((self.out / name).read_bytes(), (other / name).read_bytes(), name)
        self.assertNotEqual(first["inputs"]["latents"]["blake3"], second["inputs"]["latents"]["blake3"])
        self.assertEqual(first["diagnostics"], second["diagnostics"])

    def test_noncontiguous_training_groups_select_correct_rows(self):
        order = [4, 0, 2, 5, 1, 3]
        self.latents = self.latents[order]
        self.targets = self.targets[order]
        self.document["groups"] = [self.document["groups"][i] for i in order]
        self.write_arrays()
        report = self.run_fit()
        self.assertEqual(report["split"]["train_rows"], [1, 2, 4, 5])
        np.testing.assert_allclose(self.read_array("anchor.npy"), [1., 1.], atol=1e-14)

    def test_interchange_fitted_readout_takes_source_value(self):
        self.run_fit(method="interchange", ridge_alpha=.01)
        mean, scale, filters = (self.read_array(name) for name in ("anchor.npy", "scale.npy", "filters.npy"))
        base, source = self.latents[4], self.latents[5]
        edited = base - (base - source) @ self.read_array("v.npy") @ self.read_array("u.npy").T
        np.testing.assert_allclose(((edited - mean) / scale) @ filters,
                                   ((source - mean) / scale) @ filters, atol=1e-12)

    def test_zero_random_controls_does_not_emit_unusable_manifest(self):
        report = self.run_fit(random_controls=0)
        self.assertIsNone(report["control_arms"])
        self.assertFalse((self.out / "control-arms.json").exists())

    def test_overlapping_groups_refuse_before_array_access(self):
        self.document["split"]["heldout"].append("train-a")
        self.document["latents"]["path"] = "does-not-exist.npy"
        self.write_manifest()
        with self.assertRaisesRegex(fitting.FitError, "overlap"):
            self.run_fit()
        self.assert_no_report()

    def test_incomplete_duplicate_absent_and_empty_split_groups_refuse(self):
        original = copy.deepcopy(self.document)
        invalid = [
            {"train": ["train-a"], "heldout": ["heldout"]},
            {"train": ["train-a", "train-a", "train-b"], "heldout": ["heldout"]},
            {"train": ["train-a", "train-b", "ghost"], "heldout": ["heldout"]},
            {"train": ["train-a", "train-b"], "heldout": []},
        ]
        for split in invalid:
            with self.subTest(split=split):
                self.document = copy.deepcopy(original)
                self.document["split"] = split
                self.write_manifest()
                with self.assertRaises(fitting.FitError):
                    self.run_fit()
                self.assert_no_report()

    def test_input_digest_mismatch_refuses_before_fitting(self):
        self.document["targets"]["blake3"] = "00" * 32
        self.write_manifest()
        with patch.object(fitting, "fit_intervention_factors") as core:
            with self.assertRaisesRegex(fitting.FitError, "digest"):
                self.run_fit()
            core.assert_not_called()
        self.assert_no_report()

    def test_group_count_and_array_layout_validation(self):
        self.targets = np.ones((2, 3))
        self.write_arrays()
        with self.assertRaises(fitting.FitError):
            self.run_fit()
        self.assert_no_report()

    def test_nonfinite_targets_and_object_arrays_refuse(self):
        for target in (np.array([2., 0., 0., -2., np.nan, 8.]), np.array(["x"] * 6)):
            with self.subTest(dtype=target.dtype):
                self.targets = target
                self.write_arrays()
                with self.assertRaises(fitting.FitError):
                    self.run_fit()
                self.assert_no_report()

    def test_float32_and_fortran_layouts_are_supported(self):
        self.latents = np.asfortranarray(self.latents, dtype="<f4")
        self.targets = self.targets.astype("<f4")
        self.write_arrays()
        self.run_fit()
        retained = np.eye(2) - self.read_array("u.npy") @ self.read_array("v.npy").T
        np.testing.assert_allclose(retained, [[.5, -1.], [-.25, .5]], atol=1e-12)

    def test_symlink_and_duplicate_json_keys_refuse(self):
        link = self.root / "linked.npy"
        link.symlink_to(self.root / "latents.npy")
        self.document["latents"]["path"] = link.name
        self.write_manifest()
        with self.assertRaises(fitting.FitError):
            self.run_fit()
        self.document["latents"]["path"] = "latents.npy"
        self.manifest.write_text(json.dumps(self.document)[:-1] + ', "tap": "other"}')
        with self.assertRaises(fitting.FitError):
            self.run_fit()
        self.assert_no_report()

    def test_private_and_licence_marks_join_both_sidecars_everywhere(self):
        for name, namespace, licence in (("latents.mark.json", "partner-a", "lic-a"),
                                          ("latents.npy.mark.json", "partner-b", "lic-b"),
                                          ("inputs.json.mark.json", "split-owner", "lic-c")):
            (self.root / name).write_text(json.dumps({
                "schema": experiment.MARK_SCHEMA, "private_namespaces": [namespace],
                "licences": [licence], "parents": [],
            }))
        report = self.run_fit(mark="public")
        self.assertEqual(report["mark"]["private_namespaces"], ["partner-a", "partner-b", "split-owner"])
        self.assertEqual(report["mark"]["licences"], ["lic-a", "lic-b", "lic-c"])
        for name in [*report["artifacts"], "fit.json"]:
            mark = json.loads((self.out / (name + ".mark.json")).read_text())
            self.assertEqual(mark["private_namespaces"], report["mark"]["private_namespaces"])
            self.assertEqual(mark["licences"], report["mark"]["licences"])
            self.assertIn(report["inputs"]["latents"]["blake3"], mark["parents"])

    def test_changed_sources_or_lineage_cannot_publish(self):
        real_fit = fitting.fit_intervention_factors
        for change in ("latents", "manifest", "lineage"):
            with self.subTest(change=change):
                self.write_arrays()
                destination = self.root / ("changed-" + change)

                def mutate(*args, **kwargs):
                    result = real_fit(*args, **kwargs)
                    if change == "latents":
                        with (self.root / "latents.npy").open("ab") as handle:
                            handle.write(b"changed")
                    elif change == "manifest":
                        with self.manifest.open("a") as handle:
                            handle.write(" ")
                    else:
                        (self.root / "targets.npy.mark.json").write_text(json.dumps({
                            "schema": experiment.MARK_SCHEMA, "private_namespaces": ["late"], "licences": [],
                        }))
                    return result

                with patch.object(fitting, "fit_intervention_factors", side_effect=mutate):
                    with self.assertRaises(fitting.FitError):
                        self.run_fit(out_dir=destination)
                self.assert_no_report(destination)

    def test_joint_input_quota_output_quota_and_deadline_refuse(self):
        input_size = sum((self.root / (role + ".npy")).stat().st_size for role in ("latents", "targets"))
        with self.assertRaisesRegex(fitting.FitError, "quota|budget|bytes"):
            self.run_fit(input_quota_bytes=input_size - 1)
        with self.assertRaisesRegex(fitting.FitError, "quota|budget|bytes"):
            self.run_fit(output_quota_bytes=1000)
        self.assert_no_report()
        with patch.object(fitting.time, "monotonic", side_effect=itertools.count()):
            with self.assertRaisesRegex(fitting.FitError, "wall|time"):
                self.run_fit(out_dir=self.root / "timed", wall_time_s=.5)
        self.assert_no_report(self.root / "timed")

    def test_existing_destination_is_never_overwritten(self):
        self.out.mkdir()
        marker = self.out / "keep.txt"
        marker.write_text("existing")
        with self.assertRaises(fitting.FitError):
            self.run_fit()
        self.assertEqual(marker.read_text(), "existing")
        self.assert_no_report()

    def test_real_cli_emits_usable_bundle_and_refusal_exit(self):
        command = [sys.executable, str(WORKERS / "nexar_wm_fit.py"),
                   "--manifest", str(self.manifest), "--out-dir", str(self.out),
                   "--mark", "synthetic", "--random-controls", "1", "--seed", "5"]
        env = {**os.environ, "OPENBLAS_NUM_THREADS": "1", "OMP_NUM_THREADS": "1", "MKL_NUM_THREADS": "1"}
        result = subprocess.run(command, capture_output=True, text=True, env=env, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["status"], "ok")
        self.assertEqual(json.loads((self.out / "fit.json").read_text())["schema"], fitting.FIT_SCHEMA)
        second = subprocess.run(command, capture_output=True, text=True, env=env, timeout=30)
        self.assertEqual(second.returncode, 2)
        self.assertEqual(json.loads(second.stderr)["status"], "refused")

    def test_fitted_bundle_runs_through_existing_campaign_orchestration(self):
        # The existing protocol double isolates bundle/orchestrator composition.
        # This does not substitute for a saved-checkpoint integration test.
        from test_nexar_wm_interventions import LocalClient

        fitted = self.run_fit(method="interchange", mark="private:fit-source")
        model = self.root / "checkpoint"
        model.mkdir()
        (model / "config.json").write_text("{}")
        for name, value in (("base.npy", self.latents[4:5]), ("source.npy", self.latents[5:6])):
            with (self.root / name).open("wb") as handle:
                np.save(handle, value, allow_pickle=False)
        campaign_out = self.root / "campaign"
        defaults = dict(
            instances=[], write_allowed=True, headless=False, corrupt_job=None,
            change_shape_job=None, fail_shutdown=False, mutate_config=False,
            mutate_lineage=False, mutate_control_manifest=None, mutate_case_manifest=None,
            signed_zero_job=None, receipt_override=None, receipt_drop=None,
            initialization_override=None, selection={"output_path": [], "invocation": 0},
            clock=None, request_seconds=0.0,
        )
        with patch.multiple(LocalClient, **defaults), patch.object(experiment, "WorkerClient", LocalClient):
            report = experiment.run_campaign(
                cases=[{"name": "heldout-pair", "group_id": "heldout",
                        "frames_npy": self.root / "base.npy", "source_frames_npy": self.root / "source.npy"}],
                model_dir=model, u=self.out / "u.npy", v=self.out / "v.npy", tap="hidden",
                out_dir=campaign_out, mark="public", alphas=(0., 1.), seed=5,
                control_arms=self.out / "control-arms.json",
            )
        self.assertEqual(report["configuration"]["control_manifest"]["blake3"], fitted["control_arms"]["blake3"])
        self.assertEqual(report["mark"]["private_namespaces"], ["fit-source"])
        case = report["cases"][0]
        self.assertTrue(case["controls"]["zero_edit"]["bit_identical"])
        self.assertTrue(case["controls"]["self_anchor"]["allclose"])
        self.assertEqual(len(case["control_arms"]), 2)
        final = case["observations"][-1]
        speed = self.read_array(final["heads"]["speed"]["edited"]["name"], campaign_out)
        distance = self.read_array(final["heads"]["distance"]["edited"]["name"], campaign_out)
        np.testing.assert_allclose(speed, -4., atol=1e-12)
        np.testing.assert_allclose(distance, [[-4., 16.], [-8., 32.]], atol=1e-11)
        self.assertEqual(len(report["measurements"]), 12)
        self.assertTrue((campaign_out / "report.json").exists())

    def test_absent_adjacent_concept_refuses_without_publishing_artifacts(self):
        for label, a, b in (
            ("unit", 1.0, math.nextafter(1.0, 2.0)),
            ("big", float(2**53), float(2**53) + 2.0),
        ):
            # Training rows form a balanced independent crossing; held-out rows are
            # perfectly correlated to verify held-out data never leaks into centering.
            self.latents = np.array([
                [a, 0.0], [a, 0.0], [b, 0.0], [b, 0.0], [10.0, 0.0], [20.0, 0.0],
            ], dtype=float)
            self.targets = np.array([a, b, a, b, 10.0, 20.0], dtype=float)
            self.write_arrays()
            for method in ("leace", "interchange"):
                destination = self.root / f"absent-{label}-{method}"
                with self.subTest(label=label, method=method):
                    with self.assertRaisesRegex(fitting.FitError, "rank 0"):
                        self.run_fit(out_dir=destination, method=method, ridge_alpha=1e-6)
                    self.assertFalse(destination.exists())
                    self.assert_no_report(destination)

        # CLI must also refuse and publish nothing for the exact balanced crossing.
        cli_out = self.root / "absent-cli"
        command = [
            sys.executable, str(WORKERS / "nexar_wm_fit.py"),
            "--manifest", str(self.manifest), "--out-dir", str(cli_out),
            "--mark", "synthetic", "--method", "leace", "--random-controls", "2", "--seed", "5",
        ]
        env = {**os.environ, "OPENBLAS_NUM_THREADS": "1", "OMP_NUM_THREADS": "1", "MKL_NUM_THREADS": "1"}
        result = subprocess.run(command, capture_output=True, text=True, env=env, timeout=30)
        self.assertEqual(result.returncode, 2)
        self.assertEqual(json.loads(result.stderr)["status"], "refused")
        self.assertFalse(cli_out.exists())

    def test_correlated_adjacent_bundle_publishes_exact_scale_and_preserves_split(self):
        a = 1.0
        b = math.nextafter(a, 2.0)
        half_step = (b - a) * 0.5
        ridge = 1e-6
        self.latents = np.array([
            [a, 0.0], [a, 0.0], [b, 0.0], [b, 0.0], [5.0, 9.0], [9.0, -2.0],
        ], dtype=float)
        self.targets = np.array([a, a, b, b, 100.0, -100.0], dtype=float)
        self.write_arrays()
        first_out = self.root / "adj-first"
        first = self.run_fit(out_dir=first_out, method="leace", ridge_alpha=ridge, random_controls=2, seed=7)
        np.testing.assert_allclose(self.read_array("scale.npy", first_out), [half_step, 1.0], rtol=1e-14)
        np.testing.assert_allclose(
            self.read_array("filters.npy", first_out), [[half_step / (1.0 + ridge)], [0.0]], rtol=1e-14,
        )
        np.testing.assert_allclose(
            self.read_array("u.npy", first_out) @ self.read_array("v.npy", first_out).T,
            [[1.0, 0.0], [0.0, 0.0]], atol=1e-13,
        )
        self.assertEqual(first["diagnostics"]["constant_feature_indices"], [1])

        # Mutating held-out rows must leave every fitted array byte-identical.
        self.latents[4:] = [[1e30, -1e30], [-1e30, 1e30]]
        self.targets[4:] = [-1e40, 1e40]
        self.write_arrays()
        second_out = self.root / "adj-second"
        self.run_fit(out_dir=second_out, method="leace", ridge_alpha=ridge, random_controls=2, seed=7)
        for name in first["artifacts"]:
            if name.endswith(".npy"):
                self.assertEqual((first_out / name).read_bytes(), (second_out / name).read_bytes(), name)


if __name__ == "__main__":
    unittest.main()

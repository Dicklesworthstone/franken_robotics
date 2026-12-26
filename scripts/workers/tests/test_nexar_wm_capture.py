"""Capture orchestration and optional real offline checkpoint integrations.

LocalClient is an explicit protocol double for pooling, split and failure-path
tests. The optional integrations launch the shipped worker from the session
client or capture CLI against saved weights with the real loader and forward.
"""

import contextlib
import copy
import io
import json
import os
from pathlib import Path
import subprocess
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
    import nexar_wm_capture as capture
    import nexar_wm_fit as fit
except ImportError:
    np = capture = fit = None

from test_nexar_wm_interventions import LocalClient  # noqa: E402
import nexar_wm_interventions as experiment  # noqa: E402
import test_nexar_wm_interventions_checkpoint as checkpoint_fixture  # noqa: E402


class CaptureClient(LocalClient):
    """A file-authenticating double; it provides no checkpoint proof."""

    transform_tap = None
    after_shutdown = None

    def _stage(self, name, payload, *, deadline, digest=None):
        with (self.scratch / name).open("xb") as handle:
            handle.write(payload)
        return {"name": name, "blake3": capture.hash_bytes(payload)}

    def request(self, job, job_id, **kwargs):
        response = super().request(job, job_id, **kwargs)
        if job == "infer" and self.transform_tap is not None:
            descriptor = next(item for item in response["outputs"] if item["name"].endswith(".hidden.npy"))
            array = self.read_array(descriptor)
            value = self.transform_tap(array, job_id)
            path = self.scratch / descriptor["name"]
            with path.open("wb") as handle:
                np.save(handle, value, allow_pickle=False)
            descriptor.update(blake3=capture.hash_bytes(path.read_bytes()), bytes=path.stat().st_size)
        if job == "shutdown" and self.after_shutdown is not None:
            self.after_shutdown(self)
        return response


@unittest.skipUnless(np is not None, "optional NumPy is required")
class CaptureTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="frob-wm-capture-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.model = self.root / "checkpoint"
        self.model.mkdir()
        (self.model / "config.json").write_text('{"model_type":"local-test"}', encoding="utf-8")
        self.values = [[-2, -1], [2, -1], [-2, 1], [2, 1], [5, 9], [9, -2]]
        self.document = {
            "schema": capture.INPUT_SCHEMA, "tap": "hidden",
            "split": {"train": ["drive-train"], "heldout": ["drive-heldout"]},
            "cases": [],
        }
        for index, value in enumerate(self.values):
            filename = f"frames-{index}.npy"
            path = self.root / filename
            np.save(path, np.asarray([value], dtype="<f8"), allow_pickle=False)
            self.document["cases"].append({
                "name": f"clip-{index}", "group_id": "drive-train" if index < 4 else "drive-heldout",
                "frames": {"path": filename, "blake3": capture.hash_bytes(path.read_bytes())},
                "target": value[0] / 2 + value[1],
            })
        self.manifest = self.root / "capture-inputs.json"
        self.save_manifest()
        self.client = type("ConfiguredCaptureClient", (CaptureClient,), {"instances": []})
        patcher = patch.object(capture, "WorkerClient", self.client)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.counter = 0

    def save_manifest(self):
        self.manifest.write_text(json.dumps(self.document), encoding="utf-8")

    def arguments(self, **changes):
        self.counter += 1
        result = {
            "manifest": self.manifest, "model_dir": self.model,
            "out_dir": self.root / f"result-{self.counter}", "mark": "synthetic",
        }
        result.update(changes)
        return result

    def success(self, **changes):
        arguments = self.arguments(**changes)
        report = capture.capture_dataset(**arguments)
        out = arguments["out_dir"]
        self.assertEqual(json.loads((out / "capture.json").read_text()), report)
        self.assertFalse((out / "capture.pending.json").exists())
        self.assertTrue(self.client.instances[-1].closed)
        self.assertFalse(any(report["authorization"].values()))
        return report, out

    def refusal(self, pattern=None, **changes):
        arguments = self.arguments(**changes)
        if pattern is None:
            with self.assertRaises(capture.CaptureError):
                capture.capture_dataset(**arguments)
        else:
            with self.assertRaisesRegex(capture.CaptureError, pattern):
                capture.capture_dataset(**arguments)
        self.assertFalse((arguments["out_dir"] / "capture.json").exists())
        return arguments["out_dir"]

    def test_persistent_pretrained_capture_feeds_training_only_fitter(self):
        self.document["model_weight_id"] = "a" * 64
        self.save_manifest()
        report, out = self.success(seed=2**64 - 1, mark="private:capture-input")
        client = self.client.instances[0]
        self.assertEqual(len(self.client.instances), 1)
        self.assertEqual([call["job"] for call in client.calls], ["describe"] + ["infer"] * 6 + ["shutdown"])
        for call in client.calls[1:-1]:
            self.assertEqual(call["params"], {
                "seed": str(2**64 - 1), "tap_layers": ["hidden"], "init": "pretrained", "init_seed": "0",
            })
        np.testing.assert_array_equal(np.load(out / "latents.npy"), self.values)
        np.testing.assert_array_equal(
            np.load(out / "targets.npy"), [[case["target"]] for case in self.document["cases"]],
        )
        for row, value in zip(report["rows"], self.values, strict=True):
            speed = value[0]
            np.testing.assert_array_equal(
                np.load(out / row["heads"]["distance"]["output"]["name"]),
                [[speed, speed**2], [2 * speed, 2 * speed**2]],
            )
            self.assertEqual(row["tap"]["shape"], [1, 2])
        prepared = fit.prepare_factors(
            manifest=out / "fit-inputs.json", out_dir=self.root / "factors",
            mark="synthetic", random_controls=1, ridge_alpha=0,
        )
        np.testing.assert_array_equal(np.load(self.root / "factors" / "anchor.npy"), [0, 0])
        np.testing.assert_array_equal(np.load(self.root / "factors" / "scale.npy"), [2, 1])
        self.assertEqual(prepared["split"]["train_rows"], [0, 1, 2, 3])
        self.assertEqual(prepared["split"]["heldout_rows"], [4, 5])
        self.assertEqual(prepared["declared_tap_selection"], client.selection)
        self.assertEqual(prepared["declared_model_weight_id"], "a" * 64)
        self.assertFalse(report["model_identity_attested"])
        self.assertFalse(report["group_provenance_attested"])
        self.assertFalse(report["identities"]["checkpoint_reference_verified"])

        # Exercise the complete production capture -> fit -> campaign path.
        # Only the checkpoint client is the explicitly named protocol double.
        bundle = self.root / "factors" / "fit.json"
        campaign_out = self.root / "fitted-campaign"
        heldout = report["rows"][4]
        campaign_client = type("CampaignProtocolDouble", (LocalClient,), {
            "instances": [], "selection": copy.deepcopy(client.selection),
        })
        with patch.object(experiment, "WorkerClient", campaign_client):
            campaign = experiment.run_fitted_campaign(
                fit_bundle=bundle, model_dir=self.model, out_dir=campaign_out,
                mark="synthetic", alphas=(0.0, 1.0),
                cases=[{
                    "name": heldout["name"], "group_id": heldout["group_id"],
                    "frames_npy": out / heldout["frames"]["name"],
                }],
            )
        self.assertEqual(campaign["fit_bundle"]["report"]["blake3"], capture.hash_bytes(bundle.read_bytes()))
        self.assertTrue(campaign["fit_bundle"]["declared_heldout_membership_checked"])
        self.assertIn(heldout["group_id"], campaign["fit_bundle"]["split"]["heldout_groups"])
        self.assertNotIn(heldout["group_id"], campaign["fit_bundle"]["split"]["train_groups"])
        self.assertEqual(campaign["fit_bundle"]["declared_tap_selection"], report["tap_selection"])
        self.assertEqual(campaign["mark"]["private_namespaces"], ["capture-input"])
        self.assertEqual(len(campaign_client.instances), 1)
        self.assertTrue(campaign_client.instances[0].closed)
        case = campaign["cases"][0]
        self.assertTrue(case["controls"]["zero_edit"]["bit_identical"])
        self.assertTrue(case["controls"]["self_anchor"]["allclose"])
        self.assertEqual(len(case["control_arms"]), 1)
        edited = case["observations"][-1]["heads"]
        np.testing.assert_allclose(
            np.load(campaign_out / edited["speed"]["edited"]["name"]), -6.5, atol=1e-12,
        )
        np.testing.assert_allclose(
            np.load(campaign_out / edited["distance"]["edited"]["name"]),
            [[-6.5, 42.25], [-13.0, 84.5]], atol=1e-12,
        )

    def test_readonly_tap_and_exact_empty_or_zero_selectors(self):
        self.client.write_allowed = False
        for selection in ({}, {"output_path": [], "invocation": 0}):
            with self.subTest(selection=selection):
                self.client.selection = selection
                self.document["tap_selection"] = copy.deepcopy(selection)
                self.save_manifest()
                report, out = self.success()
                self.assertEqual(report["tap_selection"], selection)
                self.assertEqual(json.loads((out / "fit-inputs.json").read_text())["tap_selection"], selection)
        self.document["tap_selection"] = {}
        self.save_manifest()
        self.refusal("selection")
        self.assertEqual([call["job"] for call in self.client.instances[-1].calls], ["describe"])

    def test_pooling_uses_all_leading_axes_without_flattening_features(self):
        tensor = np.array([[[1, 3], [3, 5]], [[5, 7], [7, 9]]], dtype=np.float64)
        self.client.transform_tap = staticmethod(lambda _array, _job: tensor.copy())
        report, out = self.success()
        np.testing.assert_array_equal(np.load(out / "latents.npy"), [[4, 6]] * 6)
        self.assertEqual(report["pooling"]["reduced_axes"], [0, 1])
        self.assertEqual(report["pooling"]["source_shape"], [2, 2, 2])
        self.assertFalse(report["pooling"]["token_level_erasure_verified"])
        for row in report["rows"]:
            np.testing.assert_array_equal(np.load(out / row["tap"]["name"]), tensor)

    def test_joint_targets_and_fortran_float32_frames_are_preserved(self):
        for index, case in enumerate(self.document["cases"]):
            case["target"] = [case["target"], index / 3]
            path = self.root / case["frames"]["path"]
            np.save(path, np.asfortranarray([self.values[index]], dtype="<f4"), allow_pickle=False)
            case["frames"]["blake3"] = capture.hash_bytes(path.read_bytes())
        self.save_manifest()
        report, out = self.success()
        self.assertEqual(np.load(out / "targets.npy").shape, (6, 2))
        for case, row in zip(self.document["cases"], report["rows"], strict=True):
            self.assertEqual((out / row["frames"]["name"]).read_bytes(), (self.root / case["frames"]["path"]).read_bytes())

    def test_invalid_split_refuses_before_arrays_and_worker(self):
        original = copy.deepcopy(self.document)
        bad_splits = [
            {"train": ["drive-train"], "heldout": ["drive-train", "drive-heldout"]},
            {"train": ["drive-train", "drive-train"], "heldout": ["drive-heldout"]},
            {"train": ["drive-train"], "heldout": ["missing"]},
            {"train": [], "heldout": ["drive-heldout"]},
            {"train": ["drive-heldout"], "heldout": ["drive-train"]},
        ]
        for split in bad_splits:
            with self.subTest(split=split):
                self.document = copy.deepcopy(original)
                self.document["split"] = split
                self.document["cases"][0]["frames"]["path"] = "absent.npy"
                self.save_manifest()
                with patch.object(capture, "_snapshot_file") as reader:
                    self.refusal()
                    reader.assert_not_called()
                self.assertEqual(self.client.instances, [])

    def test_bad_targets_duplicate_names_and_unknown_fields_refuse(self):
        original = copy.deepcopy(self.document)
        changes = [
            lambda value: value["cases"][0].update(target=True),
            lambda value: value["cases"][0].update(target=[]),
            lambda value: value["cases"][0].update(target=[1, 2, 3]),
            lambda value: value["cases"][0].update(target=float("nan")),
            lambda value: value["cases"][1].update(name=value["cases"][0]["name"]),
            lambda value: value.update(unrecognized=True),
        ]
        for change in changes:
            with self.subTest(change=change):
                self.document = copy.deepcopy(original)
                change(self.document)
                self.save_manifest()
                self.refusal()
                self.assertEqual(self.client.instances, [])

    def test_digest_and_symlink_refusals_happen_before_worker_start(self):
        expected = self.document["cases"][0]["frames"]["blake3"]
        self.document["cases"][0]["frames"]["blake3"] = "0" * 64
        self.save_manifest()
        self.refusal("digest")
        self.assertIsNone(self.client.instances[-1].pid)
        self.assertEqual(self.client.instances[-1].calls, [])
        self.document["cases"][0]["frames"]["blake3"] = expected
        linked = self.root / "linked.npy"
        linked.symlink_to(self.root / "frames-0.npy")
        self.document["cases"][0]["frames"]["path"] = linked.name
        self.save_manifest()
        self.refusal()
        self.assertIsNone(self.client.instances[-1].pid)

    def test_all_window_shapes_checked_before_first_forward(self):
        path = self.root / "frames-5.npy"
        np.save(path, np.asarray([[1], [2]], dtype=np.float64), allow_pickle=False)
        self.document["cases"][5]["frames"]["blake3"] = capture.hash_bytes(path.read_bytes())
        self.save_manifest()
        self.refusal("shape")
        self.assertEqual([call["job"] for call in self.client.instances[-1].calls], ["describe"])

    def test_empty_drifting_and_overflowing_taps_refuse_without_success(self):
        variants = [
            lambda _array, _job: np.empty((0, 2), dtype=np.float64),
            lambda _array, job: np.ones((2 if job.endswith("0001") else 1, 2)),
            lambda _array, _job: np.full((2, 2), np.finfo(np.float64).max),
        ]
        for transform in variants:
            with self.subTest(transform=transform):
                self.client.transform_tap = staticmethod(transform)
                self.refusal()
                self.assertTrue(self.client.instances[-1].closed)

    def test_private_marks_join_both_conventions_checkpoint_and_manifest(self):
        def mark(path, namespace, licence):
            path.write_text(json.dumps({
                "schema": "frob.wm.mark/1", "private_namespaces": [namespace], "licences": [licence],
            }), encoding="utf-8")
        mark(self.root / "capture-inputs.json.mark.json", "manifest", "Manifest-L")
        mark(self.root / "frames-0.npy.mark.json", "frame-a", "Frame-A")
        mark(self.root / "frames-0.mark.json", "frame-b", "Frame-B")
        mark(self.model / "model.mark.json", "checkpoint", "Model-L")
        (self.model / "model_license.toml").write_text('license_id = "Checkpoint-License"\n', encoding="utf-8")
        report, out = self.success(mark="private:caller")
        self.assertEqual(report["mark"]["private_namespaces"], ["caller", "checkpoint", "frame-a", "frame-b", "manifest"])
        self.assertEqual(report["mark"]["licences"], ["Checkpoint-License", "Frame-A", "Frame-B", "Manifest-L", "Model-L"])
        for name in [*report["artifacts"], "capture.json"]:
            sidecar = json.loads((out / (name + ".mark.json")).read_text())
            for key in ("schema", "private_namespaces", "licences"):
                self.assertEqual(sidecar[key], report["mark"][key])
            self.assertIn(report["inputs"]["manifest"]["blake3"], sidecar["parents"])
        fitted = fit.prepare_factors(
            manifest=out / "fit-inputs.json", out_dir=self.root / "private-factors",
            mark="synthetic", random_controls=0,
        )
        self.assertEqual(fitted["mark"], report["mark"])

    def test_input_output_and_per_forward_quotas_include_sidecars(self):
        report, out = self.success()
        total = sum(path.stat().st_size for path in out.rglob("*") if path.is_file())
        array_bytes = sum(item["bytes"] for name, item in report["artifacts"].items() if name.endswith(".npy"))
        self.assertGreater(total, array_bytes)
        self.refusal(input_quota_bytes=self.manifest.stat().st_size + 1)
        self.refusal(output_quota_bytes=total - 128)
        self.refusal(per_forward_output_quota_bytes=1)
        with patch.object(capture, "MAX_METADATA_BYTES", 128):
            self.refusal()

    def test_manifest_configuration_lineage_and_frame_drift_refuse(self):
        for mutation in ("manifest", "config", "lineage", "frames"):
            with self.subTest(mutation=mutation):
                self.client.mutate_case_manifest = self.manifest if mutation == "manifest" else None
                self.client.mutate_config = mutation == "config"
                self.client.mutate_lineage = mutation == "lineage"
                if mutation == "frames":
                    def mutate(_client):
                        with (self.root / "frames-0.npy").open("r+b") as handle:
                            handle.seek(-8, os.SEEK_END)
                            handle.write(b"\x00" * 8)
                    self.client.after_shutdown = staticmethod(mutate)
                self.refusal("changed")
                self.assertTrue(self.client.instances[-1].closed)

    def test_worker_inventory_is_reserved_before_any_response_sidecars(self):
        _report, reference = self.success()
        staged_bytes = sum(
            path.stat().st_size for path in (reference / "worker").iterdir()
            if path.name.startswith("frames_")
        )
        response_bytes = sum(
            path.stat().st_size for path in (reference / "worker").iterdir()
            if path.name.startswith("capture_0000.") and path.name.endswith(".npy")
        )
        sidecar_bytes = (reference / "worker" / "capture_0000.hidden.npy.mark.json").stat().st_size
        quota = staged_bytes + response_bytes + sidecar_bytes - 1
        failed = self.refusal(output_quota_bytes=quota)
        actual_bytes = sum(path.stat().st_size for path in failed.rglob("*") if path.is_file())
        self.assertLessEqual(actual_bytes, quota)

    def test_retained_output_drift_is_rejected_before_publication(self):
        def mutate(client):
            with (client.scratch / "capture_0000.hidden.npy").open("ab") as handle:
                handle.write(b"changed")
        self.client.after_shutdown = staticmethod(mutate)
        self.refusal()

    def test_lineage_drift_during_final_artifact_scan_prevents_publication(self):
        sidecar = self.root / "capture-inputs.json.mark.json"
        original_mark = {
            "schema": "frob.wm.mark/1", "private_namespaces": ["initial"], "licences": [],
        }
        sidecar.write_text(json.dumps(original_mark), encoding="utf-8")
        snapshot = capture._snapshot_file
        mutated = []

        def mutate_after_snapshot(path, *, maximum, deadline):
            result = snapshot(path, maximum=maximum, deadline=deadline)
            if Path(path).name == "capture.pending.json":
                sidecar.write_text(json.dumps({
                    **original_mark, "private_namespaces": ["changed"],
                }), encoding="utf-8")
                mutated.append(Path(path).name)
            return result

        with patch.object(capture, "_snapshot_file", mutate_after_snapshot):
            self.refusal("lineage changed")
        self.assertEqual(mutated, ["capture.pending.json"])

    def test_deadline_initialization_and_shutdown_are_required(self):
        clock = SimpleNamespace(now=0.0)
        self.client.clock = clock
        self.client.request_seconds = 0.1
        with patch.object(capture.time, "monotonic", lambda: clock.now):
            self.refusal("wall-time", wall_time_s=0.15)
        self.client.clock = None
        self.client.initialization_override = {"mode": "random", "seed": "0"}
        self.refusal("initialization")
        self.client.initialization_override = None
        self.client.fail_shutdown = True
        self.refusal("shutdown")

    def test_output_must_be_new_and_cli_emits_structured_results(self):
        self.refusal("new", out_dir=self.root)
        output, errors = io.StringIO(), io.StringIO()
        out = self.root / "cli-result"
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(errors):
            status = capture.main([
                "--manifest", str(self.manifest), "--model-dir", str(self.model),
                "--out-dir", str(out), "--mark", "synthetic",
            ])
        self.assertEqual(status, 0, errors.getvalue())
        self.assertEqual(json.loads(output.getvalue())["rows"], 6)
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            status = capture.main(["--secret-private-argument=/private/hidden"])
        self.assertEqual(status, 2)
        refusal = json.loads(errors.getvalue())
        self.assertEqual(refusal["status"], "refused")
        self.assertNotIn("/private/hidden", errors.getvalue())


@unittest.skipIf(
    checkpoint_fixture.MISSING_DEPS,
    "optional checkpoint dependencies unavailable: " + ", ".join(checkpoint_fixture.MISSING_DEPS),
)
class CheckpointCaptureTests(unittest.TestCase):
    setUp = checkpoint_fixture.CheckpointInterventionTests.setUp
    stage = checkpoint_fixture.CheckpointInterventionTests.stage

    def enable_forward_trace(self):
        trace = self.root / "capture-forwards.jsonl"
        config_path = self.checkpoint / "config.json"
        config = json.loads(config_path.read_text())
        config["trace_file"] = str(trace)
        config_path.write_text(json.dumps(config), encoding="utf-8")
        return trace

    def test_checkpoint_session_keeps_authenticated_heads_after_rejecting_gym_requests(self):
        scratch = self.root / "scratch"
        scratch.mkdir()
        trace = self.enable_forward_trace()
        with patch.dict(os.environ, self.environment), capture.WorkerClient(
            model_dir=self.checkpoint, scratch_dir=scratch, device="cpu",
        ) as client:
            pid = client.pid
            frames = client.stage_array("frames.npy", np.array([[2, 0]], dtype=np.float32))
            for name in ("before", "after"):
                if name == "after":
                    info = client.request("describe", "description")["description"]
                    self.assertEqual(info["device"], "cpu")
                with self.assertRaisesRegex(capture.ClientError, "sidecars cannot be disabled"):
                    client.request("infer", name, inputs=[frames], params={"head_sidecars": False})
                self.assertEqual(list(scratch.iterdir()), [scratch / "frames.npy"])
            result = client.request("infer", "baseline", inputs=[frames], params={"tap_layers": ["tap"]})
            heads = result["heads"]
            self.assertEqual(set(heads), {"ego_speed", "ego_path", "risk"})
            self.assertEqual(len(result["outputs"]), 4)
            np.testing.assert_array_equal(client.read_array(heads["ego_path"]["output"]), [[2, 4], [4, 8]])
            self.assertEqual(client.read_array(heads["ego_speed"]["output"]).item(), 2)
            self.assertAlmostEqual(client.read_array(heads["risk"]["output"]).item(), 0.2)
            self.assertEqual(client.pid, pid)
            self.assertEqual(client.request("shutdown", "stop")["status"], "ok")
        events = [json.loads(line)["event"] for line in trace.read_text().splitlines()]
        self.assertEqual(events, ["load", "forward"])

    def test_real_capture_cli_reuses_one_loaded_checkpoint_and_retains_nonlinear_heads(self):
        import numpy as np

        values = [[-2, -1], [2, -1], [-2, 1], [2, 1], [5, 9], [9, -2]]
        cases = []
        for index, row in enumerate(values):
            self.stage(f"capture-{index}", row, (1, 2))
            path = self.root / f"capture-{index}.npy"
            cases.append({
                "name": f"clip-{index}", "group_id": "training" if index < 4 else "heldout",
                "frames": {"path": path.name, "blake3": capture.hash_bytes(path.read_bytes())},
                "target": row[0] / 2 + row[1],
            })
        manifest = self.root / "capture-inputs.json"
        manifest.write_text(json.dumps({
            "schema": capture.INPUT_SCHEMA, "tap": "tap", "cases": cases,
            "split": {"train": ["training"], "heldout": ["heldout"]},
        }), encoding="utf-8")
        trace = self.enable_forward_trace()
        out = self.root / "captured"
        result = subprocess.run(
            [sys.executable, str(WORKERS / "nexar_wm_capture.py"),
             "--manifest", str(manifest), "--model-dir", str(self.checkpoint),
             "--out-dir", str(out), "--mark", "synthetic", "--wall-time-s", "60",
             "--output-quota-bytes", "1048576"],
            cwd=self.root, env=self.environment, text=True, capture_output=True, timeout=75,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(json.loads(result.stdout)["status"], "ok")
        report = json.loads((out / "capture.json").read_text())
        np.testing.assert_array_equal(np.load(out / "latents.npy"), values)
        events = [json.loads(line) for line in trace.read_text().splitlines()]
        self.assertEqual(sum(event["event"] == "load" for event in events), 1)
        self.assertEqual(sum(event["event"] == "forward" for event in events), len(values))
        self.assertEqual(report["tap_selection"], {"output_path": ["hidden_states", 1, "latent"]})
        for row, value in zip(report["rows"], values, strict=True):
            speed = value[0]
            np.testing.assert_array_equal(
                np.load(out / row["heads"]["ego_path"]["output"]["name"]),
                [[speed, speed**2], [2 * speed, speed**3]],
            )
        fitted = fit.prepare_factors(
            manifest=out / "fit-inputs.json", out_dir=self.root / "fitted",
            mark="synthetic", random_controls=1,
        )
        self.assertEqual(fitted["split"]["train_rows"], [0, 1, 2, 3])
        np.testing.assert_array_equal(np.load(self.root / "fitted" / "anchor.npy"), [0, 0])


if __name__ == "__main__":
    unittest.main()

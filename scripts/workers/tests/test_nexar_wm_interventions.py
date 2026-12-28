"""Paired experiment orchestration, controls, and conservative lineage joins.

The local client double computes explicit nonlinear outputs to isolate runner
decisions. The separate checkpoint integration suite covers the real framed
worker and Hugging Face loader path.
"""

import copy
import io
import json
import math
import os
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

WORKERS = Path(__file__).resolve().parents[1]
if str(WORKERS) not in sys.path:
    sys.path.insert(0, str(WORKERS))
# The worker scripts are sibling standalone modules rather than a package.
import nexar_wm_interventions as experiment  # noqa: E402

try:
    import numpy as np
except ImportError:
    np = None


class LocalClient:
    """A file-authenticating protocol double, without any checkpoint factory."""

    instances = []
    write_allowed = True
    headless = False
    corrupt_job = None
    change_shape_job = None
    fail_shutdown = False
    mutate_config = False
    mutate_lineage = False
    mutate_control_manifest = None
    mutate_case_manifest = None
    signed_zero_job = None
    receipt_override = None
    receipt_drop = None
    initialization_override = None
    selection = {"output_path": ["nested", 0], "invocation": 1}
    clock = None
    request_seconds = 0.0
    inference_params = experiment.WorkerClient.inference_params
    _inference_mode = "nexar-hf"
    _head_sidecars = False

    def __init__(self, **kwargs):
        self.scratch = Path(kwargs["scratch_dir"])
        self.model_dir = Path(kwargs["model_dir"])
        self.timeout_s = kwargs["timeout_s"]
        self.calls = []
        self.closed = False
        self.pid = None
        self.__class__.instances.append(self)

    def __enter__(self):
        self.pid = 123
        return self

    def __exit__(self, *_args):
        self.close()

    def close(self):
        self.closed = True

    def stage_file(self, name, source_path):
        payload = Path(source_path).read_bytes()
        with (self.scratch / name).open("xb") as handle:
            handle.write(payload)
        return {"name": name, "blake3": experiment.hash_file(self.scratch / name)}

    def stage_array(self, name, array):
        with (self.scratch / name).open("xb") as handle:
            np.save(handle, np.asarray(array, dtype=np.float64), allow_pickle=False)
        return {"name": name, "blake3": experiment.hash_file(self.scratch / name)}

    def read_array(self, descriptor):
        path = self.scratch / descriptor["name"]
        if experiment.hash_file(path) != descriptor["blake3"]:
            raise experiment.ClientError("input digest mismatch")
        array = np.load(path, allow_pickle=False)
        if not np.isfinite(array).all():
            raise experiment.ClientError("non-finite array")
        return array

    def request(self, job, job_id, *, inputs=None, params=None, output_quota_bytes=None):
        params = params or {}
        if job in ("infer", "infer-edit"):
            params = self.inference_params(params)
        self.calls.append({"job": job, "job_id": job_id, "params": copy.deepcopy(params),
                           "quota": output_quota_bytes, "timeout": self.timeout_s})
        if self.clock is not None:
            self.clock.now += self.request_seconds
        ipc_reply = {
            "schema": "frob.wm.ipc/1", "job": job, "job_id": job_id,
            "status": "ok", "model_mode": "nexar-hf", "outputs": [],
            "authorization": {
                "execution_authorized": False, "hardware_safety_signoff": False,
                "sim_to_real_certified": False,
            },
        }
        if job == "describe":
            ipc_reply["description"] = {
                "input": {"dtype": "<f8", "rank": 2, "shape": [1, 2]},
                "taps": {
                    "read": ["hidden", "downstream"],
                    "write": ["hidden"] if self.write_allowed else [],
                },
                "heads": [] if self.headless else [
                    {"name": "speed", "kind": "speed", "output_shape": [], "unit": "m/s"},
                    {"name": "distance", "kind": "ego-path", "output_shape": [2, 2], "unit": "m"},
                ],
            }
            for field, selector in (("outputs", "output_path"), ("invocations", "invocation")):
                if selector in self.selection:
                    ipc_reply["description"]["taps"][field] = {"hidden": copy.deepcopy(self.selection[selector])}
            return ipc_reply
        if job == "shutdown":
            if self.fail_shutdown:
                raise experiment.ClientError("planted shutdown failure")
            if self.mutate_config:
                with (self.model_dir / "config.json").open("a", encoding="utf-8") as handle:
                    handle.write(" ")
            if self.mutate_lineage:
                (self.model_dir / "model.mark.json").write_text(json.dumps({
                    "schema": experiment.MARK_SCHEMA, "private_namespaces": ["new-private"], "licences": [],
                }), encoding="utf-8")
            if self.mutate_control_manifest is not None:
                with self.mutate_control_manifest.open("a", encoding="utf-8") as handle:
                    handle.write(" ")
            if self.mutate_case_manifest is not None:
                with self.mutate_case_manifest.open("a", encoding="utf-8") as handle:
                    handle.write(" ")
            return ipc_reply
        ipc_reply["initialization"] = self.initialization_override or {"mode": "pretrained"}
        latent = self.read_array(inputs[0]).astype(np.float64)
        if job == "infer-edit":
            factors = {role: self.read_array(value) for role, value in params["edit"].items()}
            latent = latent - params["alpha"] * (latent - factors["anchor"]) @ factors["v"] @ factors["u"].T
            ipc_reply["edit"] = {
                "tap": params["tap"], "alpha": params["alpha"],
                "blake3": experiment._edit_digest(params, self.selection), **copy.deepcopy(self.selection),
            }
            if self.receipt_override:
                ipc_reply["edit"].update(self.receipt_override)
            if self.receipt_drop:
                ipc_reply["edit"].pop(self.receipt_drop, None)
        if job_id == self.corrupt_job:
            latent = latent + 0.25
        speed = float(latent[0, 0])
        heads = {
            "speed": np.asarray(speed),
            "distance": np.asarray([[speed, speed * speed], [2 * speed, 2 * speed * speed]]),
        }
        if job_id == self.change_shape_job:
            heads["distance"] = heads["distance"].reshape(4)
        if job_id == self.signed_zero_job:
            heads["speed"] = np.asarray(-0.0)
        ipc_reply["heads"] = {}
        tap_arrays = [latent if tap == "hidden" else latent * np.array([2.0, 3.0]) for tap in params["tap_layers"]]
        if sum(experiment._npy_size(value, np) for value in [*tap_arrays, *heads.values()]) > output_quota_bytes:
            raise experiment.ClientError("output quota exceeded")

        def output(name, array):
            descriptor = self.stage_array(name, array)
            descriptor["bytes"] = (self.scratch / name).stat().st_size
            ipc_reply["outputs"].append(descriptor)
            return descriptor

        for tap, value in zip(params["tap_layers"], tap_arrays, strict=True):
            output(job_id + "." + tap + ".npy", value)
        for name, value in heads.items():
            descriptor = output(job_id + ".head." + name + ".npy", value)
            ipc_reply["heads"][name] = {
                "kind": "speed" if name == "speed" else "ego-path",
                "shape": list(value.shape), "output": descriptor,
            }
        return ipc_reply


class LineageDigestTests(unittest.TestCase):
    def setUp(self):
        experiment._cached_lineage_digest.cache_clear()
        self.addCleanup(experiment._cached_lineage_digest.cache_clear)
        self.temp = tempfile.TemporaryDirectory(prefix="frob-wm-lineage-cache-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    @staticmethod
    def mark_payload(namespace="tenant-a"):
        return json.dumps({
            "schema": experiment.MARK_SCHEMA, "private_namespaces": [namespace],
            "licences": ["research-only"], "parents": ["a" * 64, "b" * 64],
        }, sort_keys=True).encode("utf-8")

    def test_cached_digests_equal_the_existing_blake3_implementation(self):
        payloads = [b"", b"lineage", self.mark_payload()]
        expected = [experiment.hash_bytes(payload) for payload in payloads]
        with patch.object(experiment, "hash_bytes", wraps=experiment.hash_bytes) as digest:
            for payload, value in zip(payloads, expected, strict=True):
                self.assertEqual(experiment._lineage_digest(payload), value)
                self.assertEqual(experiment._lineage_digest(bytes(bytearray(payload))), value)
            self.assertEqual(digest.call_count, len(payloads))

    def test_identical_sidecars_share_hashing_but_are_each_read_and_parsed(self):
        paths = {"first": self.root / "first.npy", "second": self.root / "second.npy"}
        payload = self.mark_payload()
        for path in paths.values():
            Path(str(path) + ".mark.json").write_bytes(payload)
        with (
            patch.object(experiment, "hash_bytes", wraps=experiment.hash_bytes) as digest,
            patch.object(experiment, "_metadata_bytes", wraps=experiment._metadata_bytes) as read,
            patch.object(experiment.json, "loads", wraps=json.loads) as parse,
        ):
            first = experiment._lineage("public", paths)
            second = experiment._lineage("public", paths)
        self.assertEqual(first, second)
        self.assertEqual(first[0]["private_namespaces"], ["tenant-a"])
        self.assertEqual([item["role"] for item in first[1]], ["first", "second"])
        self.assertEqual(digest.call_count, 1)
        self.assertEqual(read.call_count, 4)
        self.assertEqual(parse.call_count, 4)

    def test_same_path_and_mtime_with_changed_bytes_changes_mark_and_digest(self):
        path = self.root / "input.npy"
        sidecar = Path(str(path) + ".mark.json")
        sidecar.write_bytes(self.mark_payload("tenant-a"))
        before = sidecar.stat()
        with patch.object(experiment, "hash_bytes", wraps=experiment.hash_bytes) as digest:
            first = experiment._lineage("public", {"input": path})
            sidecar.write_bytes(self.mark_payload("tenant-b"))
            os.utime(sidecar, ns=(before.st_atime_ns, before.st_mtime_ns))
            self.assertEqual(sidecar.stat().st_size, before.st_size)
            self.assertEqual(sidecar.stat().st_mtime_ns, before.st_mtime_ns)
            second = experiment._lineage("public", {"input": path})
        self.assertEqual(first[0]["private_namespaces"], ["tenant-a"])
        self.assertEqual(second[0]["private_namespaces"], ["tenant-b"])
        self.assertNotEqual(first[1][0]["blake3"], second[1][0]["blake3"])
        self.assertEqual(digest.call_count, 2)
        sidecar.write_bytes(b'{"schema":"invalid"}')
        with self.assertRaisesRegex(experiment.ExperimentError, "invalid lineage sidecar"):
            experiment._lineage("public", {"input": path})

    def test_checkpoint_licence_is_reread_and_revalidated(self):
        path = self.root / "model_license.toml"
        path.write_text('license_id = "research-only"\n', encoding="utf-8")
        with patch.object(experiment, "hash_bytes", wraps=experiment.hash_bytes) as digest:
            first = experiment._lineage("public", {}, self.root)
            self.assertEqual(experiment._lineage("public", {}, self.root), first)
            self.assertEqual(digest.call_count, 1)
            path.write_text('license_id = "different"\n', encoding="utf-8")
            second = experiment._lineage("public", {}, self.root)
            self.assertEqual(digest.call_count, 2)
        self.assertEqual(second[0]["licences"], ["different"])
        self.assertNotEqual(first[1][0]["blake3"], second[1][0]["blake3"])
        path.write_text('license_id = []\n', encoding="utf-8")
        with self.assertRaisesRegex(experiment.ExperimentError, "identifier is missing or invalid"):
            experiment._lineage("public", {}, self.root)

    def test_cache_evicts_older_payloads_with_a_fixed_entry_bound(self):
        bound = experiment.MAX_CACHED_LINEAGE_DIGESTS
        payloads = [str(index).encode("ascii") for index in range(bound + 1)]
        with patch.object(experiment, "hash_bytes", wraps=experiment.hash_bytes) as digest:
            for payload in payloads[:bound]:
                experiment._lineage_digest(payload)
            experiment._lineage_digest(payloads[0])
            experiment._lineage_digest(payloads[bound])
            self.assertEqual(digest.call_count, bound + 1)
            experiment._lineage_digest(payloads[0])
            self.assertEqual(digest.call_count, bound + 1)
            experiment._lineage_digest(payloads[1])
            self.assertEqual(digest.call_count, bound + 2)
        self.assertEqual(experiment._cached_lineage_digest.cache_info().currsize, bound)

    def test_large_payloads_bypass_cache_without_changing_the_digest(self):
        boundary = b"a" * experiment.MAX_CACHED_LINEAGE_PAYLOAD_BYTES
        oversized = boundary + b"a"
        expected = {payload: experiment.hash_bytes(payload) for payload in (boundary, oversized)}
        with patch.object(experiment, "hash_bytes", wraps=experiment.hash_bytes) as digest:
            for payload in (boundary, oversized):
                for _ in range(2):
                    self.assertEqual(experiment._lineage_digest(payload), expected[payload])
            self.assertEqual(digest.call_count, 3)
        self.assertEqual(experiment._cached_lineage_digest.cache_info().currsize, 1)

    def test_mutable_payloads_cannot_be_used_as_cache_keys(self):
        with self.assertRaisesRegex(experiment.ExperimentError, "immutable bytes"):
            experiment._lineage_digest(bytearray(self.mark_payload()))
        self.assertEqual(experiment._cached_lineage_digest.cache_info().currsize, 0)


@unittest.skipUnless(np is not None, "optional NumPy is required")
class InterventionRunnerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="frob-wm-interventions-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.model_dir = self.root / "checkpoint"
        self.model_dir.mkdir()
        (self.model_dir / "config.json").write_text('{"model_type":"local-test"}', encoding="utf-8")
        self.paths = {}
        for name, value in {
            "frames": [[1.0, 2.0]], "source": [[3.0, 4.0]],
            "u": [[1.0], [0.0]], "v": [[1.0], [0.0]], "anchor": [0.0, 0.0],
        }.items():
            path = self.root / (name + ".npy")
            np.save(path, np.asarray(value, dtype=np.float64), allow_pickle=False)
            self.paths[name] = path
        self.client = type("ConfiguredClient", (LocalClient,), {"instances": []})
        self.patcher = patch.object(experiment, "WorkerClient", self.client)
        self.patcher.start()
        self.addCleanup(self.patcher.stop)
        self.counter = 0

    def kwargs(self, **changes):
        self.counter += 1
        args = {
            "model_dir": self.model_dir, "frames_npy": self.paths["frames"],
            "u": self.paths["u"], "v": self.paths["v"], "tap": "hidden",
            "source_frames_npy": self.paths["source"], "out_dir": self.root / f"result-{self.counter}",
            "mark": "synthetic", "alphas": [0.0, 0.5, 1.0], "read_taps": ["downstream"],
        }
        args.update(changes)
        return args

    def matched_controls(self, directory=None):
        directory = directory or self.root
        result = []
        for name, kind, u, v in (
            ("unused-direction", "random", [[0.0], [1.0]], [[0.0], [1.0]]),
            ("scene-direction", "nuisance", [[0.5], [0.0]], [[1.0], [0.0]]),
        ):
            arm = {"name": name, "kind": kind}
            for role, value in (("u", u), ("v", v)):
                arm[role] = directory / f"{name}-{role}.npy"
                np.save(arm[role], np.asarray(value, dtype=np.float64), allow_pickle=False)
            result.append(arm)
        return result

    def campaign_cases(self):
        frames, source = self.root / "second-frames.npy", self.root / "second-source.npy"
        np.save(frames, np.asarray([[2.0, 7.0]]), allow_pickle=False)
        np.save(source, np.asarray([[4.0, 9.0]]), allow_pickle=False)
        return [
            {"name": "first", "group_id": "drive-a", "frames_npy": self.paths["frames"], "source_frames_npy": self.paths["source"]},
            {"name": "second", "group_id": "drive-b", "frames_npy": frames, "source_frames_npy": source},
        ]

    def campaign_kwargs(self, **changes):
        args = self.kwargs()
        args.pop("frames_npy")
        args.pop("source_frames_npy")
        args["cases"] = changes["cases"] if "cases" in changes else self.campaign_cases()
        args.update(changes)
        return args

    def test_campaign_reuses_worker_and_factors_with_distinct_case_baselines(self):
        args = self.campaign_kwargs(control_arms=self.matched_controls())
        report = experiment.run_campaign(**args)
        self.assertEqual(report["schema"], experiment.CAMPAIGN_SCHEMA)
        self.assertEqual(len(self.client.instances), 1)
        client = self.client.instances[0]
        self.assertEqual([call["job_id"] for call in client.calls if call["job"] == "infer"],
                         ["p00_base", "p00_src", "p01_base", "p01_src"])
        self.assertEqual(sum(call["job"] == "describe" for call in client.calls), 1)
        self.assertEqual(sum(call["job"] in ("infer", "infer-edit") for call in client.calls), 34)
        self.assertEqual(report["configuration"]["planning"], {"forward_jobs": 34, "measurement_rows": 36, "output_arrays": 136})
        self.assertEqual(len(report["measurements"]), 36)
        self.assertEqual([(case["name"], case["group_id"]) for case in report["cases"]], [("first", "drive-a"), ("second", "drive-b")])
        self.assertEqual(report["cases"][0]["inputs"]["u"], report["cases"][1]["inputs"]["u"])
        job_ids = [call["job_id"] for call in client.calls]
        for index, case in enumerate(report["cases"]):
            prefix = f"p{index:02d}"
            first_dose = job_ids.index(prefix + "_d00")
            for suffix in ("_zero", "_self", "c00_zero", "c00_self", "c01_zero", "c01_self"):
                self.assertLess(job_ids.index(prefix + suffix), first_dose)
            speeds = [float(client.read_array(row["heads"]["speed"]["edited"])) for row in case["observations"]]
            self.assertEqual(speeds, [1.0 + index, 2.0 + index, 3.0 + index])
            self.assertEqual(case["inputs"]["anchor"]["name"], prefix + "_src.hidden.npy")
            self.assertEqual({row["group_id"] for row in report["measurements"] if row["case"] == case["name"]}, {case["group_id"]})
        self.assertEqual(len(report["requests"]), len(client.calls))
        self.assertEqual(report["usage"]["retained_array_bytes"], sum(row["bytes"] for row in report["artifacts"]))
        self.assertEqual(json.loads((args["out_dir"] / "report.json").read_text()), report)

    def test_campaign_records_negotiated_head_transport_for_raw_worker_replay(self):
        # Exercise campaign recording after the BADAS3 capability handshake.
        # The nonlinear fixture isolates transport from checkpoint numerics.
        self.client._inference_mode = "badas3"
        self.client._head_sidecars = True
        args = self.campaign_kwargs(alphas=[1.0])
        experiment.run_campaign(**args)
        requests = json.loads((args["out_dir"] / "report.json").read_text())["requests"]
        calls = self.client.instances[0].calls
        self.assertEqual({call["job"] for call in calls}, {"describe", "infer", "infer-edit", "shutdown"})
        for recorded, actual in zip(requests, calls, strict=True):
            self.assertEqual(recorded["job_id"], actual["job_id"])
            self.assertEqual(recorded["params"], actual["params"])
            if recorded["job"] in ("infer", "infer-edit"):
                self.assertIs(recorded["params"]["head_sidecars"], True)
            else:
                self.assertEqual(recorded["params"], {})

    def test_later_case_control_failure_keeps_partial_arrays_without_report(self):
        self.client.corrupt_job = "p01c00_zero"
        args = self.campaign_kwargs(control_arms=self.matched_controls())
        with self.assertRaisesRegex(experiment.ExperimentError, "control changed"):
            experiment.run_campaign(**args)
        self.assertTrue((args["out_dir"] / "p00_d02.head.speed.npy").is_file())
        self.assertTrue((args["out_dir"] / "p01c00_zero.head.speed.npy").is_file())
        self.assertFalse((args["out_dir"] / "p01_d00.head.speed.npy").exists())
        self.assertFalse((args["out_dir"] / "report.json").exists())
        self.assertEqual(len(self.client.instances), 1)
        self.assertTrue(self.client.instances[0].closed)

    def test_campaign_checks_every_frame_contract_before_any_forward(self):
        cases = self.campaign_cases()
        args = self.campaign_kwargs(cases=cases)
        np.save(cases[1]["frames_npy"], np.asarray([2.0, 7.0]), allow_pickle=False)
        with self.assertRaisesRegex(experiment.ExperimentError, "input rank"):
            experiment.run_campaign(**args)
        self.assertFalse(any(call["job"] in ("infer", "infer-edit") for call in self.client.instances[-1].calls))
        self.assertFalse((args["out_dir"] / "report.json").exists())

    def test_campaign_budgets_are_global_across_cases(self):
        args = self.campaign_kwargs()
        staged = sum(self.paths[role].stat().st_size for role in ("u", "v"))
        staged += sum(Path(case[role]).stat().st_size for case in args["cases"] for role in ("frames_npy", "source_frames_npy"))
        per_inference = sum(experiment._npy_size(value, np) for value in (
            np.ones((1, 2)), np.ones((1, 2)), np.asarray(1.0), np.ones((2, 2)),
        ))
        args["total_output_quota_bytes"] = staged + experiment._npy_size(np.zeros((2, 1)), np) + 8 * per_inference - 1
        with self.assertRaisesRegex(experiment.ClientError, "quota"):
            experiment.run_campaign(**args)
        self.assertEqual(self.client.instances[-1].calls[-1]["job_id"], "p01_base")
        self.assertFalse((args["out_dir"] / "report.json").exists())

        clock = SimpleNamespace(now=100.0)
        self.client.clock, self.client.request_seconds = clock, 1.0
        args = self.campaign_kwargs(alphas=[1.0], wall_time_s=6.5)
        with patch.object(experiment.time, "monotonic", side_effect=lambda: clock.now):
            with self.assertRaisesRegex(experiment.ExperimentError, "wall-time budget"):
                experiment.run_campaign(**args)
        self.assertEqual(self.client.instances[-1].calls[-1]["job_id"], "p01_base")
        self.assertEqual(self.client.instances[-1].calls[-1]["timeout"], 0.5)
        self.assertFalse((args["out_dir"] / "report.json").exists())

    def test_campaign_case_schema_names_and_groups_are_bounded(self):
        cases = self.campaign_cases()
        first = cases[0]
        invalid = (
            [], [first] * 65, [first, {**cases[1], "name": first["name"].upper()}],
            [{key: value for key, value in first.items() if key != "group_id"}],
            [{**first, "name": "../case"}], [{**first, "name": "a" * 65}],
            [{**first, "group_id": "drive/one"}], [{**first, "group_id": "g" * 129}],
            [{**first, "extra": 1}], [{**first, "anchor": self.paths["anchor"]}],
            [{**first, "frames_npy": ""}],
        )
        for index, value in enumerate(invalid):
            with self.subTest(index=index), self.assertRaises(experiment.ExperimentError):
                experiment.run_campaign(**self.campaign_kwargs(cases=value))
        manifest = self.root / "invalid-cases.json"
        for document in (
            {"schema": experiment.CASES_SCHEMA, "cases": []},
            {"schema": "other", "cases": []},
            {"schema": experiment.CASES_SCHEMA, "cases": [], "extra": 1},
        ):
            with self.subTest(document=document):
                manifest.write_text(json.dumps(document), encoding="utf-8")
                with self.assertRaises(experiment.ExperimentError):
                    experiment.run_campaign(**self.campaign_kwargs(cases=manifest))
        self.assertEqual(self.client.instances, [])
        # Repeated groups remain explicit identities; they do not promise an
        # independent sample or a held-out partition.
        cases[1]["group_id"] = first["group_id"]
        report = experiment.run_campaign(**self.campaign_kwargs(cases=cases, alphas=[1.0]))
        self.assertEqual({row["group_id"] for row in report["measurements"]}, {first["group_id"]})

    def test_campaign_manifest_relative_paths_privacy_provenance_and_drift(self):
        cases = self.campaign_cases()
        directory = self.root / "case-spec"
        directory.mkdir()
        manifest = directory / "cases.json"
        document = {"schema": experiment.CASES_SCHEMA, "cases": [
            {**case, "frames_npy": "../" + Path(case["frames_npy"]).name,
             "source_frames_npy": "../" + Path(case["source_frames_npy"]).name}
            for case in cases
        ]}
        manifest.write_text(json.dumps(document), encoding="utf-8")
        Path(str(cases[1]["source_frames_npy"]) + ".mark.json").write_text(json.dumps({
            "schema": experiment.MARK_SCHEMA, "private_namespaces": ["private-casesource"], "licences": ["Case-Only"],
        }), encoding="utf-8")
        Path(str(manifest) + ".mark.json").write_text(json.dumps({
            "schema": experiment.MARK_SCHEMA, "private_namespaces": ["private-caseplan"], "licences": ["Campaign-Only"],
        }), encoding="utf-8")
        args = self.campaign_kwargs(cases=manifest, mark="public", alphas=[1.0])
        report = experiment.run_campaign(**args)
        digest = experiment.hash_file(manifest)
        self.assertEqual(report["configuration"]["case_manifest"], {"schema": experiment.CASES_SCHEMA, "blake3": digest})
        self.assertEqual(report["mark"]["private_namespaces"], ["private-caseplan", "private-casesource"])
        self.assertEqual(report["mark"]["licences"], ["Campaign-Only", "Case-Only"])
        for artifact in report["artifacts"]:
            sidecar = json.loads((args["out_dir"] / (artifact["name"] + ".mark.json")).read_text())
            self.assertEqual(sidecar["private_namespaces"], report["mark"]["private_namespaces"])
            self.assertEqual(sidecar["licences"], report["mark"]["licences"])
            self.assertIn(digest, sidecar["parents"])
        self.client.mutate_case_manifest = manifest
        changed = self.campaign_kwargs(cases=manifest, mark="public", alphas=[1.0])
        with self.assertRaisesRegex(experiment.ExperimentError, "case manifest changed"):
            experiment.run_campaign(**changed)
        self.assertFalse((changed["out_dir"] / "report.json").exists())

    def test_campaign_planning_bounds_and_standard_control_cohort(self):
        first = self.campaign_cases()[0]
        self.assertEqual(experiment._campaign_plan([first] * 10, 34, [0, 0.25, 0.5, 0.75, 1],
                                                 ["speed", "path", "distance"], ["hidden"]),
                         {"forward_jobs": 2400, "measurement_rows": 5100, "output_arrays": 9600})
        cases = [{**first, "name": f"case-{index:02d}"} for index in range(64)]
        controls = [{"name": f"random-{index:02d}", "kind": "random", "u": self.paths["u"], "v": self.paths["v"]}
                    for index in range(64)]
        args = self.campaign_kwargs(cases=cases, control_arms=controls, alphas=[index / 16 for index in range(17)])
        with self.assertRaisesRegex(experiment.ExperimentError, "forward-job planning limit"):
            experiment.run_campaign(**args)
        self.assertEqual(self.client.instances, [])
        self.assertFalse(args["out_dir"].exists())
        with self.assertRaisesRegex(experiment.ExperimentError, "measurement-row planning limit"):
            experiment._campaign_plan(cases, 1, list(range(17)), [f"head-{index}" for index in range(64)], ["hidden"])
        with self.assertRaisesRegex(experiment.ExperimentError, "output-array planning limit"):
            experiment._campaign_plan(cases, 3, [1], [f"head-{index}" for index in range(256)],
                                      [f"tap-{index}" for index in range(256)])
        with self.assertRaisesRegex(experiment.ExperimentError, "head filename"):
            experiment._campaign_plan([first], 1, [1], ["h" * 128], ["hidden"])

    def test_campaign_metadata_counts_sidecars_and_refuses_before_publication(self):
        args = self.campaign_kwargs(alphas=[1.0])
        report = experiment.run_campaign(**args)
        before = report["usage"]["metadata_bytes_before_report"]
        report_size = (args["out_dir"] / "report.json").stat().st_size
        self.assertEqual(report["configuration"]["metadata_quota_bytes"], 128 * 1024**2)
        self.assertEqual(before, sum(path.stat().st_size for path in args["out_dir"].glob("*.mark.json")))
        self.assertLessEqual(before + report_size, report["configuration"]["metadata_quota_bytes"])

        refused = self.campaign_kwargs(alphas=[1.0], metadata_quota_bytes=before - 1)
        with self.assertRaisesRegex(experiment.ExperimentError, "planned campaign sidecars"):
            experiment.run_campaign(**refused)
        self.assertFalse(any(call["job"] in ("infer", "infer-edit") for call in self.client.instances[-1].calls))
        self.assertFalse((refused["out_dir"] / "report.json").exists())

        quota = before + report_size // 2
        refused = self.campaign_kwargs(alphas=[1.0], metadata_quota_bytes=quota)
        with self.assertRaisesRegex(experiment.ExperimentError, "metadata quota"):
            experiment.run_campaign(**refused)
        self.assertEqual(self.client.instances[-1].calls[-1]["job"], "shutdown")
        self.assertFalse((refused["out_dir"] / "report.json").exists())
        self.assertLessEqual(sum(path.stat().st_size for path in refused["out_dir"].glob("*.json")), quota)

    def test_source_interchange_measures_nonlinear_heads_and_preserves_evidence(self):
        args = self.kwargs(seed=2**64 - 1)
        report = experiment.run_experiment(**args)
        self.assertEqual(report["schema"], "frob.wm.intervention-observations/1")
        self.assertEqual(report["configuration"]["seed"], str(2**64 - 1))
        self.assertEqual(report["configuration"]["selection"], {"output_path": ["nested", 0], "invocation": 1})
        self.assertEqual(report["inputs"]["anchor"]["name"], "source.hidden.npy")
        self.assertTrue(report["controls"]["zero_edit"]["bit_identical"])
        self.assertTrue(report["controls"]["self_anchor"]["allclose"])
        client = self.client.instances[0]
        self.assertTrue(client.closed)
        self.assertEqual([call["job_id"] for call in client.calls], [
            "describe", "baseline", "source", "zero_edit", "self_anchor", "dose_00", "dose_01", "dose_02", "shutdown",
        ])
        for call in client.calls[1:-1]:
            self.assertEqual(call["params"]["seed"], str(2**64 - 1))
            self.assertEqual(call["params"]["init"], "pretrained")
        for observation, speed, distance, squared_l2 in zip(
            report["observations"], [1, 2, 3], [1, 4, 9], [0, 50, 340], strict=True,
        ):
            head = observation["heads"]["distance"]
            value = client.read_array(head["edited"])
            self.assertEqual(float(value[0, 1]), distance)
            self.assertEqual(head["squared_l2"], squared_l2)
            self.assertEqual(observation["heads"]["speed"]["max_abs"], speed - 1)
            self.assertEqual(head["shape"], [2, 2])
        self.assertEqual(json.loads((args["out_dir"] / "report.json").read_text()), report)
        self.assertEqual(report["usage"]["retained_array_bytes"], sum(item["bytes"] for item in report["artifacts"]))
        self.assertEqual(report["configuration"]["total_output_quota_bytes"], 2 * 1024**3)
        self.assertEqual(report["configuration"]["wall_time_s"], 600.0)
        self.assertFalse(report["identities"]["checkpoint_reference_verified"])
        for artifact in report["artifacts"]:
            self.assertEqual(artifact["blake3"], experiment.hash_file(args["out_dir"] / artifact["name"]))
            self.assertTrue((args["out_dir"] / (artifact["name"] + ".mark.json")).is_file())
        self.assertFalse(any(report["authorization"].values()))
        self.assertNotIn("control_arms", report)
        self.assertNotIn("measurements", report)
        self.assertNotIn("requests", report)

    def test_matched_arms_share_baseline_and_run_all_checks_before_measurements(self):
        args = self.kwargs(control_arms=self.matched_controls())
        report = experiment.run_experiment(**args)
        self.assertEqual(len(self.client.instances), 1)
        client = self.client.instances[0]
        self.assertEqual([call["job_id"] for call in client.calls if call["job"] == "infer"], ["baseline", "source"])
        self.assertEqual([row["name"] for row in report["control_arms"]], ["unused-direction", "scene-direction"])
        self.assertEqual([row["kind"] for row in report["control_arms"]], ["random", "nuisance"])
        job_ids = [call["job_id"] for call in client.calls]
        self.assertEqual(job_ids[3:9], ["zero_edit", "self_anchor", "c00_zero", "c00_self", "c01_zero", "c01_self"])
        self.assertEqual(job_ids[9], "dose_00")
        self.assertEqual(sum(call["job"] in ("infer", "infer-edit") for call in client.calls), 17)
        self.assertEqual(len(report["measurements"]), 18)
        self.assertEqual([row["params"] for row in report["requests"]], [call["params"] for call in client.calls])
        for arm, expected in zip(report["control_arms"], ([1.0, 1.0, 1.0], [1.0, 1.5, 2.0]), strict=True):
            self.assertTrue(arm["controls"]["zero_edit"]["bit_identical"])
            self.assertTrue(arm["controls"]["self_anchor"]["allclose"])
            for observation, speed in zip(arm["observations"], expected, strict=True):
                value = client.read_array(observation["heads"]["speed"]["edited"])
                self.assertEqual(float(value), speed)
                rows = [row for row in report["measurements"] if row["arm"] == arm["name"] and row["alpha"] == observation["alpha"]]
                self.assertEqual(len(rows), 2)
                self.assertEqual({row["edit_blake3"] for row in rows}, {observation["response"]["edit"]["blake3"]})
        self.assertEqual({row["arm"] for row in report["measurements"]}, {"primary", "unused-direction", "scene-direction"})
        random_last = report["control_arms"][0]["observations"][-1]["response"]
        random_tap = next(row for row in random_last["outputs"] if row["name"] == "c00_d02.hidden.npy")
        np.testing.assert_array_equal(client.read_array(random_tap), [[1.0, 4.0]])
        self.assertEqual(report["usage"]["retained_array_bytes"], sum(row["bytes"] for row in report["artifacts"]))

    def test_retained_head_change_survives_individual_square_underflow(self):
        from nexar_wm_effects import normalized_head_effects

        # Four coordinates contribute a quarter of the smallest binary64 each.
        step = 2.0**-538
        original = self.client.stage_array

        def tiny_path(client, name, value):
            if name.endswith(".head.distance.npy"):
                changed = name.split(".")[0] in {"dose_00", "p00_d00", "c00_d00", "p00c00d00"}
                value = np.full_like(value, step if changed else 0.)
            return original(client, name, value)

        for run, arguments in ((experiment.run_experiment, self.kwargs),
                               (experiment.run_campaign, self.campaign_kwargs)):
            with self.subTest(run=run.__name__), patch.object(self.client, "stage_array", tiny_path):
                args = arguments(alphas=[1.], control_arms=self.matched_controls())
                run(**args)
                report = json.loads((args["out_dir"] / "report.json").read_text())
                case = report["cases"][0] if "cases" in report else report
                for arm, result in (("primary", case), ("unused-direction", case["control_arms"][0])):
                    head = result["observations"][0]["heads"]["distance"]
                    before, after = (np.load(args["out_dir"] / head[key]["name"], allow_pickle=False)
                                     for key in ("baseline", "edited"))
                    np.testing.assert_array_equal(after - before, np.full((2, 2), step))
                    expected = normalized_head_effects(before[None], after[None], variance=1.)[0]
                    self.assertEqual(expected, math.ulp(0.))
                    rows = [row for row in report["measurements"] if row["edited"] == head["edited"]]
                    self.assertEqual([row["arm"] for row in rows], [arm])
                    for record in (head, rows[0]):
                        self.assertEqual(record["max_abs"], step)
                        self.assertEqual(record["squared_l2"], expected)

    def test_head_change_preserves_scalar_vector_empty_and_mixed_scales(self):
        key = ("head", "test")
        descriptors = {key: {}}
        for values, maximum, total in (
            (-3., 3., 9.), ([], 0., 0.), ([0., -0.], 0., 0.),
            ([3., -4., 2.**-538], 4., 25.), ([2.**511, -2.**511], 2.**511, 2.**1023),
            ([2.**-538, -2.**-538, 2.**-538, 3 * 2.**-538], 3 * 2.**-538, 3 * math.ulp(0.)),
        ):
            with self.subTest(values=values), np.errstate(all="raise"):
                array = np.asarray(values)
                head = experiment._head_changes(
                    {key: np.zeros_like(array)}, {key: array}, descriptors, descriptors,
                    {"test": {"kind": "speed"}}, np,
                )["test"]
                self.assertEqual(head["shape"], list(array.shape))
                self.assertEqual((head["max_abs"], head["squared_l2"]), (maximum, total))
                np.testing.assert_array_equal(array, values)

    def test_unrepresentable_squared_change_prevents_publication(self):
        original = self.client.stage_array

        def huge_path(client, name, value):
            if name == "p00_d00.head.distance.npy":
                value = np.full_like(value, 1e200)
            return original(client, name, value)

        args = self.campaign_kwargs(alphas=[1.])
        with patch.object(self.client, "stage_array", huge_path):
            with self.assertRaisesRegex(experiment.ExperimentError, "head-change summary"):
                experiment.run_campaign(**args)
        self.assertTrue(self.client.instances[-1].closed)
        self.assertFalse((args["out_dir"] / "report.json").exists())

    def test_self_anchor_tolerance_is_relative_to_baseline_for_all_arms(self):
        original = self.client.stage_array
        controls = self.matched_controls()
        for filename in ("p00_self.head.speed.npy", "p00c00_self.hidden.npy",
                         "p00c01_self.downstream.npy"):
            for ratio, accepted in ((.9, True), (1.11, False)):
                with self.subTest(file=filename, ratio=ratio):
                    def change_control(client, name, value):
                        if name == filename:
                            value = np.array(value, copy=True)
                            value.flat[0] *= ratio
                        return original(client, name, value)

                    args = self.campaign_kwargs(control_arms=controls, self_anchor_atol=0.,
                                                self_anchor_rtol=.1, alphas=[1.])
                    with patch.object(self.client, "stage_array", change_control):
                        if accepted:
                            result = experiment.run_campaign(**args)
                            self.assertEqual(len(result["measurements"]), 12)
                        else:
                            with self.assertRaisesRegex(experiment.ExperimentError, "self-anchor control"):
                                experiment.run_campaign(**args)
                            jobs = [call["job_id"] for call in self.client.instances[-1].calls]
                            self.assertIn(filename.split(".")[0], jobs)
                            self.assertFalse(any("_d" in job for job in jobs))
                        self.assertTrue(self.client.instances[-1].closed)
                        self.assertEqual((args["out_dir"] / "report.json").exists(), accepted)

    def test_standalone_anchor_compares_finite_values_when_both_sides_overflow(self):
        stage = self.client.stage_array
        for observed, accepted in ((-1e308, True), (-1.5e308, False)):
            def vary_tap(client, name, value, anchor=observed):
                if name in ("baseline.downstream.npy", "zero_edit.downstream.npy"):
                    value = np.array([[1e308, 0.]])
                elif name == "self_anchor.downstream.npy":
                    value = np.array([[anchor, 0.]])
                return stage(client, name, value)

            args = self.kwargs(alphas=[1.], self_anchor_atol=0., self_anchor_rtol=2.)
            with self.subTest(observed=observed), patch.object(self.client, "stage_array", vary_tap):
                if accepted:
                    self.assertEqual(len(experiment.run_experiment(**args)["observations"]), 1)
                else:
                    with self.assertRaisesRegex(experiment.ExperimentError, "self-anchor control"):
                        experiment.run_experiment(**args)
                    jobs = [call["job_id"] for call in self.client.instances[-1].calls]
                    self.assertIn("self_anchor", jobs)
                    self.assertFalse(any(job.startswith("dose_") for job in jobs))
                self.assertTrue(self.client.instances[-1].closed)
                self.assertEqual((args["out_dir"] / "report.json").exists(), accepted)

    def test_float32_campaign_does_not_round_tolerance_to_the_prediction_dtype(self):
        stage = self.client.stage_array
        for base, anchor, atol, rtol, accepted in (
            (1., 1. + 2**-23, 2**-23, 0., True),
            (1., 1. + 2**-23, 1.19209286e-7, 0., False),
            (2.7939677e-9, -7.2060353e-9, 1e-8, 1e-6, False),
        ):
            def float32_speed(client, name, value, before=base, after=anchor):
                if not name.endswith(".head.speed.npy"):
                    return stage(client, name, value)
                path = client.scratch / name
                speed = after if name == "p00_self.head.speed.npy" else before
                with path.open("xb") as handle:
                    np.save(handle, np.asarray(speed, dtype="<f4"), allow_pickle=False)
                return {"name": name, "blake3": experiment.hash_file(path)}

            args = self.campaign_kwargs(alphas=[1.], self_anchor_atol=atol, self_anchor_rtol=rtol)
            with self.subTest(atol=atol), patch.object(self.client, "stage_array", float32_speed):
                if accepted:
                    self.assertEqual(len(experiment.run_campaign(**args)["measurements"]), 4)
                else:
                    with self.assertRaisesRegex(experiment.ExperimentError, "self-anchor control"):
                        experiment.run_campaign(**args)
                    jobs = [call["job_id"] for call in self.client.instances[-1].calls]
                    self.assertIn("p00_self", jobs)
                    self.assertFalse(any("_d" in job for job in jobs))
                self.assertTrue(self.client.instances[-1].closed)
                self.assertEqual((args["out_dir"] / "report.json").exists(), accepted)

    def test_rounded_self_anchor_boundary_keeps_the_exact_inequality(self):
        largest = np.finfo(np.float64).max
        smallest = np.finfo(np.float64).smallest_subnormal
        for base, at, rt, inside, outside in (
            (largest, 0., 1., 0., -1.),
            (smallest, 0., 1.5, 0., -smallest),
            (smallest, .5, .5, .5, -.5),
        ):
            with self.subTest(base=base, atol=at, rtol=rt):
                before = {"head": np.asarray(base)}
                experiment._compare_control(
                    before, {"head": np.asarray(inside)}, np, exact=False, atol=at, rtol=rt,
                )
                with self.assertRaisesRegex(experiment.ExperimentError, "self-anchor control"):
                    experiment._compare_control(
                        before, {"head": np.asarray(outside)}, np, exact=False, atol=at, rtol=rt,
                    )

    def test_campaign_tolerance_bounds_precede_worker_start(self):
        for key in ("self_anchor_atol", "self_anchor_rtol"):
            for invalid in (True, -1e-8, np.nextafter(1., 2.).item(), 2., float("nan"), float("inf")):
                with self.subTest(key=key, invalid=invalid):
                    args = self.campaign_kwargs(**{key: invalid})
                    count = len(self.client.instances)
                    with self.assertRaisesRegex(experiment.ExperimentError, "self-anchor"):
                        experiment.run_campaign(**args)
                    self.assertEqual(len(self.client.instances), count)
                    self.assertFalse((args["out_dir"] / "report.json").exists())
        for endpoint in (0., 1.):
            args = self.campaign_kwargs(self_anchor_atol=endpoint, self_anchor_rtol=endpoint)
            result = experiment.run_campaign(**args)
            self.assertEqual(result["configuration"]["self_anchor_atol"], endpoint)
            self.assertEqual(result["configuration"]["self_anchor_rtol"], endpoint)
        # A standalone experiment need not satisfy the campaign analyzer's upper limit.
        self.assertEqual(experiment.run_experiment(**self.kwargs(self_anchor_atol=2.))[
            "configuration"]["self_anchor_atol"], 2.)

    def test_failure_in_any_matched_arm_control_prevents_every_dose(self):
        for job_id in ("c00_zero", "c00_self", "c01_zero", "c01_self"):
            with self.subTest(job_id=job_id):
                self.client.corrupt_job = job_id
                args = self.kwargs(control_arms=self.matched_controls())
                with self.assertRaisesRegex(experiment.ExperimentError, "control changed"):
                    experiment.run_experiment(**args)
                jobs = [call["job_id"] for call in self.client.instances[-1].calls]
                self.assertFalse(any(job.startswith("dose_") or "_d" in job for job in jobs))
                self.assertFalse((args["out_dir"] / "report.json").exists())

    def test_control_metadata_and_factor_mismatch_are_rejected_before_forward(self):
        controls = self.matched_controls()
        invalid = (
            [{**controls[0], "extra": 1}], [{**controls[0], "kind": "primary"}],
            [{**controls[0], "name": "PRIMARY"}], [{**controls[0], "name": "../bad"}],
            [controls[0], {**controls[1], "name": controls[0]["name"].upper()}],
            [controls[0]] * 65,
        )
        for arms in invalid:
            with self.subTest(arms=arms), self.assertRaises(experiment.ExperimentError):
                experiment.run_experiment(**self.kwargs(control_arms=arms))
        self.assertEqual(self.client.instances, [])
        np.save(controls[1]["v"], np.ones((3, 1)), allow_pickle=False)
        args = self.kwargs(control_arms=controls)
        with self.assertRaisesRegex(experiment.ExperimentError, "primary factor shape"):
            experiment.run_experiment(**args)
        self.assertFalse(any(call["job"] in ("infer", "infer-edit") for call in self.client.instances[-1].calls))
        self.assertFalse((args["out_dir"] / "report.json").exists())

    def test_matched_arm_quota_is_shared_across_all_staging_controls_and_doses(self):
        controls = self.matched_controls()
        staged = sum(self.paths[role].stat().st_size for role in ("frames", "source", "u", "v"))
        staged += sum(arm[role].stat().st_size for arm in controls for role in ("u", "v"))
        per_inference = sum(experiment._npy_size(value, np) for value in (
            np.ones((1, 2)), np.ones((1, 2)), np.asarray(1.0), np.ones((2, 2)),
        ))
        total = staged + experiment._npy_size(np.zeros((2, 1)), np) + 12 * per_inference - 1
        args = self.kwargs(control_arms=controls, total_output_quota_bytes=total)
        with self.assertRaisesRegex(experiment.ClientError, "quota"):
            experiment.run_experiment(**args)
        last = self.client.instances[-1].calls[-1]
        self.assertEqual(last["job_id"], "c00_d00")
        self.assertEqual(last["quota"], per_inference - 1)
        self.assertFalse((args["out_dir"] / "report.json").exists())
        self.assertLessEqual(sum(path.stat().st_size for path in args["out_dir"].glob("*.npy")), total)

    def test_control_manifest_paths_marks_digest_and_drift(self):
        directory = self.root / "control-spec"
        directory.mkdir()
        controls = self.matched_controls(directory)
        manifest = directory / "controls.json"
        document = {"schema": experiment.CONTROLS_SCHEMA, "arms": [
            {**arm, "u": arm["u"].name, "v": arm["v"].name} for arm in controls
        ]}
        manifest.write_text(json.dumps(document), encoding="utf-8")
        controls[0]["v"].with_suffix(".mark.json").write_text(json.dumps({
            "schema": experiment.MARK_SCHEMA, "private_namespaces": ["private-control"], "licences": ["Control-Licence"],
        }), encoding="utf-8")
        Path(str(manifest) + ".mark.json").write_text(json.dumps({
            "schema": experiment.MARK_SCHEMA, "private_namespaces": ["private-protocol"], "licences": ["Protocol-Licence"],
        }), encoding="utf-8")
        args = self.kwargs(control_arms=manifest, mark="public")
        report = experiment.run_experiment(**args)
        digest = experiment.hash_file(manifest)
        self.assertEqual(report["configuration"]["control_manifest"], {"schema": experiment.CONTROLS_SCHEMA, "blake3": digest})
        self.assertEqual(report["mark"]["private_namespaces"], ["private-control", "private-protocol"])
        self.assertEqual(report["mark"]["licences"], ["Control-Licence", "Protocol-Licence"])
        for artifact in report["artifacts"]:
            sidecar = json.loads((args["out_dir"] / (artifact["name"] + ".mark.json")).read_text())
            self.assertEqual(sidecar["private_namespaces"], report["mark"]["private_namespaces"])
            self.assertIn(digest, sidecar["parents"])
        self.client.mutate_control_manifest = manifest
        changed = self.kwargs(control_arms=manifest)
        with self.assertRaisesRegex(experiment.ExperimentError, "manifest changed"):
            experiment.run_experiment(**changed)
        self.assertFalse((changed["out_dir"] / "report.json").exists())

    def test_control_manifest_schema_is_closed_and_nonempty(self):
        manifest = self.root / "controls.json"
        for document in (
            {"schema": experiment.CONTROLS_SCHEMA, "arms": []},
            {"schema": "other", "arms": []},
            {"schema": experiment.CONTROLS_SCHEMA, "arms": [], "extra": 1},
        ):
            with self.subTest(document=document):
                manifest.write_text(json.dumps(document), encoding="utf-8")
                with self.assertRaises(experiment.ExperimentError):
                    experiment.run_experiment(**self.kwargs(control_arms=manifest))
        self.assertEqual(self.client.instances, [])

    def test_explicit_anchor_and_unused_subspace_produce_zero_head_effect(self):
        for role in ("u", "v"):
            np.save(self.paths[role], np.asarray([[0.0], [1.0]]), allow_pickle=False)
        args = self.kwargs(source_frames_npy=None, anchor=self.paths["anchor"])
        report = experiment.run_experiment(**args)
        self.assertIsNone(report["source"])
        for observation in report["observations"]:
            for head in observation["heads"].values():
                self.assertEqual((head["max_abs"], head["squared_l2"]), (0.0, 0.0))
        last = report["observations"][-1]["response"]
        tap = next(item for item in last["outputs"] if item["name"] == "dose_02.hidden.npy")
        np.testing.assert_array_equal(self.client.instances[0].read_array(tap), [[1.0, 0.0]])

    def test_failed_controls_never_start_the_sweep_or_write_a_report(self):
        for control in ("zero_edit", "self_anchor"):
            with self.subTest(control=control):
                self.client.corrupt_job = control
                args = self.kwargs()
                with self.assertRaisesRegex(experiment.ExperimentError, "control changed"):
                    experiment.run_experiment(**args)
                client = self.client.instances[-1]
                self.assertTrue(client.closed)
                self.assertFalse(any(call["job_id"].startswith("dose_") for call in client.calls))
                self.assertFalse((args["out_dir"] / "report.json").exists())

    def test_factor_and_metadata_errors_are_rejected_before_forward(self):
        bad_factor = self.root / "bad-factor.npy"
        np.save(bad_factor, np.asarray([1.0, 0.0]), allow_pickle=False)
        cases = [
            ({"u": bad_factor}, {}),
            ({"read_taps": ["unknown"]}, {}),
            ({}, {"write_allowed": False}),
            ({}, {"headless": True}),
        ]
        for changed, flags in cases:
            with self.subTest(changed=changed, flags=flags):
                self.client.write_allowed, self.client.headless = True, False
                for name, value in flags.items():
                    setattr(self.client, name, value)
                args = self.kwargs(**changed)
                with self.assertRaises(experiment.ExperimentError):
                    experiment.run_experiment(**args)
                self.assertFalse(any(call["job"] in ("infer", "infer-edit") for call in self.client.instances[-1].calls))
                self.assertFalse((args["out_dir"] / "report.json").exists())

    def test_invalid_doses_tolerances_and_existing_output_do_not_start_worker(self):
        changes = [
            {"alphas": []}, {"alphas": [0.5, 0.5]}, {"alphas": [float("nan")]},
            {"alphas": [True]}, {"alphas": [-0.1]}, {"alphas": [1.1]},
            {"alphas": [i / 18 for i in range(18)]},
            {"self_anchor_atol": -1.0}, {"self_anchor_rtol": float("inf")},
            {"seed": True}, {"seed": 2**64}, {"anchor": self.paths["anchor"]},
            {"total_output_quota_bytes": 0}, {"total_output_quota_bytes": 16 * 1024**3 + 1},
            {"wall_time_s": 0}, {"wall_time_s": 3601}, {"wall_time_s": float("nan")},
        ]
        for changed in changes:
            with self.subTest(changed=changed), self.assertRaises(experiment.ExperimentError):
                experiment.run_experiment(**self.kwargs(**changed))
        args = self.kwargs()
        args["out_dir"].mkdir()
        sentinel = args["out_dir"] / "existing.txt"
        sentinel.write_text("retain", encoding="utf-8")
        with self.assertRaisesRegex(experiment.ExperimentError, "must be new"):
            experiment.run_experiment(**args)
        self.assertEqual(sentinel.read_text(), "retain")
        self.assertEqual(self.client.instances, [])

    def test_split_role_cli_is_exclusive_to_fitted_campaigns(self):
        args = ["--model-dir", str(self.model_dir), "--out-dir", str(self.root / "manual-role"),
                "--mark", "public", "--cases", str(self.root / "unused-cases.json"),
                "--u", str(self.paths["u"]), "--v", str(self.paths["v"]), "--tap", "hidden"]
        for role in ("train", "heldout"):
            with patch("sys.stderr", new_callable=io.StringIO) as output:
                with self.assertRaises(SystemExit) as refused:
                    experiment.main(args + ["--split-role", role])
            self.assertEqual(refused.exception.code, 2)
            self.assertIn("--split-role requires --fit-bundle", output.getvalue())
        self.assertEqual(self.client.instances, [])
        self.assertFalse((self.root / "manual-role").exists())

    def test_total_quota_counts_staged_arrays_and_limits_each_inference(self):
        staged_bytes = sum(self.paths[role].stat().st_size for role in ("frames", "source", "u", "v"))
        args = self.kwargs(total_output_quota_bytes=staged_bytes - 1)
        with self.assertRaisesRegex(experiment.ExperimentError, "staged inputs"):
            experiment.run_experiment(**args)
        self.assertEqual(self.client.instances, [])
        self.assertFalse(args["out_dir"].exists())

        args = self.kwargs(total_output_quota_bytes=staged_bytes + 64)
        with self.assertRaisesRegex(experiment.ClientError, "quota"):
            experiment.run_experiment(**args)
        self.assertEqual([call["quota"] for call in self.client.instances[-1].calls], [64, 64])
        self.assertFalse((args["out_dir"] / "report.json").exists())
        self.assertEqual(sum(path.stat().st_size for path in args["out_dir"].glob("*.npy")), staged_bytes)

    def test_total_quota_rejects_generated_zero_factor_before_staging(self):
        staged_bytes = sum(self.paths[role].stat().st_size for role in ("frames", "source", "u", "v"))
        per_inference = sum(experiment._npy_size(value, np) for value in (
            np.ones((1, 2)), np.ones((1, 2)), np.asarray(1.0), np.ones((2, 2)),
        ))
        zero_size = experiment._npy_size(np.zeros((2, 1)), np)
        args = self.kwargs(total_output_quota_bytes=staged_bytes + 2 * per_inference + zero_size - 1)
        with self.assertRaisesRegex(experiment.ExperimentError, "generated array"):
            experiment.run_experiment(**args)
        self.assertFalse((args["out_dir"] / "zero_u.npy").exists())
        self.assertFalse((args["out_dir"] / "report.json").exists())

    def test_whole_session_deadline_reduces_request_timeouts_and_stops_the_run(self):
        clock = SimpleNamespace(now=100.0)
        self.client.clock, self.client.request_seconds = clock, 1.0
        args = self.kwargs(wall_time_s=2.5, timeout_s=60)
        with patch.object(experiment.time, "monotonic", side_effect=lambda: clock.now):
            with self.assertRaisesRegex(experiment.ExperimentError, "wall-time budget"):
                experiment.run_experiment(**args)
        self.assertEqual([call["timeout"] for call in self.client.instances[-1].calls], [2.5, 1.5, 0.5])
        self.assertFalse((args["out_dir"] / "report.json").exists())
        self.assertTrue(self.client.instances[-1].closed)

    def test_config_worker_or_lineage_drift_prevents_publication(self):
        args = self.kwargs()
        self.client.mutate_config = True
        with self.assertRaisesRegex(experiment.ExperimentError, "identity changed"):
            experiment.run_experiment(**args)
        self.assertFalse((args["out_dir"] / "report.json").exists())
        self.client.mutate_config = False

        original_hash = experiment.hash_file
        worker_path = WORKERS / "nexar_wm_worker.py"
        worker_hashes = 0

        def changed_worker_hash(path):
            nonlocal worker_hashes
            if Path(path) == worker_path:
                worker_hashes += 1
                if worker_hashes == 2:
                    return "f" * 64
            return original_hash(path)

        args = self.kwargs()
        with patch.object(experiment, "hash_file", side_effect=changed_worker_hash):
            with self.assertRaisesRegex(experiment.ExperimentError, "identity changed"):
                experiment.run_experiment(**args)
        self.assertFalse((args["out_dir"] / "report.json").exists())

        args = self.kwargs()
        self.client.mutate_lineage = True
        with self.assertRaisesRegex(experiment.ExperimentError, "lineage changed"):
            experiment.run_experiment(**args)
        self.assertFalse((args["out_dir"] / "report.json").exists())

    def test_receipts_bind_selector_presence_and_actual_edit_digests(self):
        digests = []
        for selection in ({}, {"output_path": [], "invocation": 0}):
            self.client.selection = selection
            report = experiment.run_experiment(**self.kwargs())
            self.assertEqual(report["configuration"]["selection"], selection)
            digests.append(report["controls"]["zero_edit"]["response"]["edit"]["blake3"])
        self.assertNotEqual(*digests)
        for override, dropped in ((None, "output_path"), (None, "invocation"),
                                  ({"invocation": False}, None), ({"blake3": "f" * 64}, None)):
            with self.subTest(override=override, dropped=dropped):
                self.client.receipt_override, self.client.receipt_drop = override, dropped
                args = self.kwargs()
                with self.assertRaisesRegex(experiment.ExperimentError, "receipt differs"):
                    experiment.run_experiment(**args)
                self.assertFalse((args["out_dir"] / "report.json").exists())

    def test_wrong_initialization_and_signed_zero_control_are_refused(self):
        self.client.initialization_override = {"mode": "random", "seed": "42"}
        args = self.kwargs()
        with self.assertRaisesRegex(experiment.ExperimentError, "initialization differs"):
            experiment.run_experiment(**args)
        self.assertFalse((args["out_dir"] / "report.json").exists())
        self.client.initialization_override = None

        np.save(self.paths["frames"], np.asarray([[0.0, 2.0]]), allow_pickle=False)
        self.client.signed_zero_job = "zero_edit"
        args = self.kwargs()
        with self.assertRaisesRegex(experiment.ExperimentError, "zero-edit control changed"):
            experiment.run_experiment(**args)
        before = np.load(args["out_dir"] / "baseline.head.speed.npy", allow_pickle=False)
        after = np.load(args["out_dir"] / "zero_edit.head.speed.npy", allow_pickle=False)
        self.assertEqual(float(before), float(after))
        self.assertNotEqual(bool(np.signbit(before)), bool(np.signbit(after)))
        self.assertFalse((args["out_dir"] / "report.json").exists())

    def test_shutdown_or_sweep_shape_failure_never_publishes_report(self):
        for flag in ("fail_shutdown", "change_shape_job"):
            with self.subTest(flag=flag):
                self.client.fail_shutdown = flag == "fail_shutdown"
                self.client.change_shape_job = "dose_01" if flag == "change_shape_job" else None
                args = self.kwargs()
                with self.assertRaises((experiment.ClientError, experiment.ExperimentError)):
                    experiment.run_experiment(**args)
                self.assertFalse((args["out_dir"] / "report.json").exists())
                self.assertTrue(self.client.instances[-1].closed)

    def test_private_sidecars_and_model_licence_cannot_be_downgraded_by_public_scope(self):
        for role, namespace, licence in (("u", "camera-a", "Private-A"), ("source", "camera-b", "Private-B")):
            sidecar = {"schema": experiment.MARK_SCHEMA, "private_namespaces": [namespace], "licences": [licence]}
            Path(str(self.paths[role]) + ".mark.json").write_text(json.dumps(sidecar), encoding="utf-8")
        (self.model_dir / "model_license.toml").write_text('license_id = "Synthetic-Test-Only"\n', encoding="utf-8")
        args = self.kwargs(mark="public")
        report = experiment.run_experiment(**args)
        self.assertEqual(report["declared_dataset_scope"], "public")
        self.assertEqual(report["mark"]["private_namespaces"], ["camera-a", "camera-b"])
        self.assertEqual(report["mark"]["licences"], ["Private-A", "Private-B", "Synthetic-Test-Only"])
        self.assertEqual(len(report["mark_sources"]), 3)
        for artifact in report["artifacts"]:
            sidecar = json.loads((args["out_dir"] / (artifact["name"] + ".mark.json")).read_text())
            self.assertEqual(sidecar["private_namespaces"], ["camera-a", "camera-b"])
            self.assertEqual(sidecar["licences"], report["mark"]["licences"])
            self.assertIn(report["inputs"]["u"]["blake3"], sidecar["parents"])

    def test_invalid_or_conflicting_sidecar_forms_are_never_ignored(self):
        stem_sidecar = self.paths["u"].with_suffix(".mark.json")
        stem_sidecar.write_text(json.dumps({
            "schema": experiment.MARK_SCHEMA, "private_namespaces": ["inherited"], "licences": [],
        }), encoding="utf-8")
        full_sidecar = Path(str(self.paths["u"]) + ".mark.json")
        for payload in ('{"schema":"other"}', '{"schema":"frob.wm.mark/1","private_namespaces":[],"private_namespaces":[],"licences":[]}'):
            with self.subTest(payload=payload):
                full_sidecar.write_text(payload, encoding="utf-8")
                args = self.kwargs()
                with self.assertRaises(experiment.ExperimentError):
                    experiment.run_experiment(**args)
                self.assertFalse(args["out_dir"].exists())
        self.assertEqual(self.client.instances, [])

    def test_dot_boundary_tap_case_and_control_identifiers_are_refused(self):
        self.assertEqual(experiment._tap_name("encoder.layer.1"), "encoder.layer.1")
        self.assertEqual(experiment._tap_name("a/b"), "a/b")
        for bad_tap in (".", ".a", "a.", "./a", "a/.", "a..b"):
            with self.subTest(tap=bad_tap):
                with self.assertRaises(experiment.ExperimentError):
                    experiment._tap_name(bad_tap)
        for bad_case in (
            {"name": ".", "group_id": "g1", "frames_npy": str(self.paths["frames"]), "anchor": str(self.paths["source"])},
            {"name": "c1", "group_id": ".", "frames_npy": str(self.paths["frames"]), "anchor": str(self.paths["source"])},
        ):
            with self.subTest(case=bad_case):
                with self.assertRaises(experiment.ExperimentError):
                    experiment._case_specs([bad_case])
        with self.assertRaises(experiment.ExperimentError):
            experiment._control_specs([{"name": ".", "kind": "random", "u": str(self.paths["u"]), "v": str(self.paths["v"])}])


if __name__ == "__main__":
    unittest.main()

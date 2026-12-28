#!/usr/bin/env python3
"""Analyze held-out intervention effects from authenticated campaign files.

This offline stage recomputes changes from retained prediction arrays, using
only captured training rows for head variance. Group labels and model identity
remain declarations. Bounds are conditional on the fitted factors and random
draws; this stage does not issue a used/unused verdict or certify independence.
Run inside the repository machine envelope as well as the stage deadline.
"""

import argparse
from contextlib import ExitStack
import json
import math
import os
from pathlib import Path
import re
import sys
import time

import numpy as np

try:
    from .nexar_wm_activation import ActivationError, collect_activation_data
    from .nexar_wm_client import SCHEMA as IPC_SCHEMA, ClientError, _npy_metadata, _open_regular, _snapshot, hash_bytes
    from .nexar_wm_effects import (
        EffectError, compare_effects, compare_interchange_effects,
        interchange_group_components, normalized_head_effects, train_head_variance,
    )
    from .nexar_wm_factors import MAX_ARRAY_BYTES
    from .nexar_wm_fit import FitError, _manifest as _fit_manifest, _selection
    from .nexar_wm_fitted import FittedBundle, _document, _group
    from .nexar_wm_manifold import ManifoldError, assess_manifold
    from .nexar_wm_readout import ReadoutError, collect_readout_data
    from .nexar_wm_retention import RetentionError, assess_probe_retention
    from .nexar_wm_tokens import TokenReprobeError, assess_token_erasure
    from .nexar_wm_interventions import (
        CAMPAIGN_SCHEMA, MARK_SCHEMA, MAX_CAMPAIGN_ARRAYS, MAX_CAMPAIGN_FORWARDS, MAX_CASES,
        ExperimentError, _DIGEST, _FILE, _alphas, _authorization, _edit_digest, _input_descriptor,
        MAX_OUTPUT_QUOTA_BYTES, _lineage, _mark_set, _tap_name, _validate_description, _validate_frames,
        _within_baseline_tolerance,
    )
except ImportError:
    from nexar_wm_activation import ActivationError, collect_activation_data
    from nexar_wm_client import SCHEMA as IPC_SCHEMA, ClientError, _npy_metadata, _open_regular, _snapshot, hash_bytes
    from nexar_wm_effects import (
        EffectError, compare_effects, compare_interchange_effects,
        interchange_group_components, normalized_head_effects, train_head_variance,
    )
    from nexar_wm_factors import MAX_ARRAY_BYTES
    from nexar_wm_fit import FitError, _manifest as _fit_manifest, _selection
    from nexar_wm_fitted import FittedBundle, _document, _group
    from nexar_wm_manifold import ManifoldError, assess_manifold
    from nexar_wm_readout import ReadoutError, collect_readout_data
    from nexar_wm_retention import RetentionError, assess_probe_retention
    from nexar_wm_tokens import TokenReprobeError, assess_token_erasure
    from nexar_wm_interventions import (
        CAMPAIGN_SCHEMA, MARK_SCHEMA, MAX_CAMPAIGN_ARRAYS, MAX_CAMPAIGN_FORWARDS, MAX_CASES,
        ExperimentError, _DIGEST, _FILE, _alphas, _authorization, _edit_digest, _input_descriptor,
        MAX_OUTPUT_QUOTA_BYTES, _lineage, _mark_set, _tap_name, _validate_description, _validate_frames,
        _within_baseline_tolerance,
    )


ANALYSIS_SCHEMA = "frob.wm.intervention-analysis/1"
CAPTURE_SCHEMA = "frob.wm.capture/1"
MAX_METADATA_BYTES = 8 * 1024 * 1024
MAX_CAMPAIGN_METADATA_BYTES = 128 * 1024 * 1024
DEFAULT_INPUT_QUOTA_BYTES = 2 * 1024 * 1024 * 1024
DEFAULT_OUTPUT_QUOTA_BYTES = MAX_METADATA_BYTES
MAX_QUOTA_BYTES = 16 * 1024 * 1024 * 1024


class AnalysisError(ValueError):
    """The selected reports cannot support a complete effect analysis."""


def _mark(value):
    if not isinstance(value, dict) or set(value) != {"schema", "private_namespaces", "licences"} or value["schema"] != MARK_SCHEMA:
        raise AnalysisError("invalid analysis input mark")
    return {"schema": MARK_SCHEMA, **{field: sorted(_mark_set(value[field])) for field in ("private_namespaces", "licences")}}


def _join_marks(*marks):
    result = {"schema": MARK_SCHEMA}
    for field in ("private_namespaces", "licences"):
        values = set().union(*(_mark(mark)[field] for mark in marks))
        if len(values) > 256:
            raise AnalysisError("analysis lineage exceeds its set bounds")
        result[field] = sorted(values)
    return result


def _descriptor(value):
    if not isinstance(value, dict) or not {"name", "blake3"} <= set(value):
        raise AnalysisError("missing analysis artifact descriptor")
    name = value["name"]
    parts = name.split("/") if isinstance(name, str) else []
    if not 1 <= len(parts) <= 2 or any(not _FILE.fullmatch(part) or ".." in part or part == "." for part in parts):
        raise AnalysisError("analysis artifacts require safe bundle-local paths")
    if len(parts) == 2 and parts[0] != "worker":
        raise AnalysisError("only captured worker artifacts may use a subdirectory")
    if not isinstance(value["blake3"], str) or not _DIGEST.fullmatch(value["blake3"]):
        raise AnalysisError("invalid analysis artifact digest")
    result = {"name": name, "blake3": value["blake3"]}
    if "bytes" in value:
        if type(value["bytes"]) is not int or not 0 < value["bytes"] <= MAX_ARRAY_BYTES:
            raise AnalysisError("invalid analysis artifact byte length")
        result["bytes"] = value["bytes"]
    return result


class _Budget:
    def __init__(self, wall_time_s, input_quota_bytes):
        self.deadline = time.monotonic() + wall_time_s
        self.maximum = input_quota_bytes
        self.used = 0

    def checkpoint(self):
        if time.monotonic() >= self.deadline:
            raise AnalysisError("analysis exceeded its wall-time budget")

    def charge(self, size):
        self.checkpoint()
        if size > self.maximum - self.used:
            raise AnalysisError("analysis exceeds its aggregate input byte quota")
        self.used += size


def _no_authority(flags):
    # A JSON number such as 0 compares equal to False in Python. Require the
    # exact flag set and literal booleans on both reports and worker replies.
    expected = _authorization()
    return (isinstance(flags, dict) and flags.keys() == expected.keys()
            and all(value is False for value in flags.values()))


class _Bundle:
    """Bounded snapshots of a report and the artifacts actually consumed.

    Artifact paths are opened relative to a pinned directory descriptor. Each
    component rejects symlinks, including the capture's worker subdirectory.
    Arrays are returned from immutable bytes, without a mutable-path reopen.
    """

    def __init__(self, path, schema, budget, stack, scope):
        self.path, self.budget = Path(path), budget
        self.root = self.path.parent
        self.scope = scope
        self.prefix = "capture" if schema == CAPTURE_SCHEMA else "campaign"
        self.lineage_snapshots = {}
        self.fd = os.open(self.root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        stack.callback(os.close, self.fd)
        self.limit = MAX_CAMPAIGN_METADATA_BYTES if schema == CAMPAIGN_SCHEMA else MAX_METADATA_BYTES
        self._observe_lineage(self.prefix + "_report", self.path)
        raw, digest = self._read_report()
        budget.charge(len(raw))
        self.identity = {"schema": schema, "bytes": len(raw), "blake3": digest}
        self.document = doc = _document(raw)
        if doc.get("schema") != schema or not _no_authority(doc.get("authorization")):
            raise AnalysisError("invalid analysis input schema or authorization")
        self.internal_mark = _mark(doc.get("mark"))
        values = doc.get("artifacts")
        if schema == CAPTURE_SCHEMA and isinstance(values, dict):
            if any(not isinstance(item, dict) or key != item.get("name") for key, item in values.items()):
                raise AnalysisError("capture artifact inventory keys disagree")
            values = list(values.values())
        if not isinstance(values, list) or not 1 <= len(values) <= MAX_CAMPAIGN_ARRAYS:
            raise AnalysisError("invalid analysis artifact inventory")
        self.inventory = {}
        self.artifact_marks = []
        for value in values:
            item = _descriptor(value)
            if "bytes" not in item or item["name"] in self.inventory:
                raise AnalysisError("duplicate or incomplete analysis artifact inventory")
            self.inventory[item["name"]] = item
            if "mark" in value:
                self.artifact_marks.append(_mark(value["mark"]))
        self.consumed = {}

    def _read_report(self):
        self.budget.checkpoint()
        fd = _open_regular(self.path.name, dir_fd=self.fd)
        return self._snapshot(fd, self.limit)

    def _snapshot(self, fd, maximum):
        try:
            if os.fstat(fd).st_size > maximum:
                raise AnalysisError("analysis input exceeds its per-file byte bound")
        except BaseException:
            os.close(fd)
            raise
        raw, digest = _snapshot(fd, deadline=self.budget.deadline)
        if len(raw) > maximum:
            raise AnalysisError("analysis input exceeds its per-file byte bound")
        self.budget.checkpoint()
        return raw, digest

    def reference(self, value):
        item = _descriptor(value)
        expected = self.inventory.get(item["name"])
        if expected is None or any(expected.get(key) != val for key, val in item.items()):
            raise AnalysisError("analysis descriptor disagrees with artifact inventory")
        return expected

    def read(self, value):
        item = self.reference(value)
        self.budget.checkpoint()
        if item["name"] not in self.consumed:
            self.budget.charge(item["bytes"])
            self._observe_lineage(self.prefix + "_" + item["name"], self.root / item["name"])
        parts = item["name"].split("/")
        parent = self.fd
        if len(parts) == 2:
            parent = os.open(parts[0], os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=self.fd)
        try:
            fd = _open_regular(parts[-1], dir_fd=parent)
        finally:
            if parent != self.fd:
                os.close(parent)
        raw, digest = self._snapshot(fd, item["bytes"])
        if digest != item["blake3"] or len(raw) != item["bytes"]:
            raise AnalysisError("analysis artifact digest or byte length mismatch")
        self.consumed[item["name"]] = item
        return raw

    def array(self, value):
        raw = self.read(value)
        dtype, shape, fortran, offset, _ = _npy_metadata(raw, deadline=self.budget.deadline)
        return np.frombuffer(raw, dtype=dtype, offset=offset).reshape(shape, order="F" if fortran else "C")

    def lineage_paths(self, prefix):
        return {prefix + "_report": self.path, **{prefix + "_" + name: self.root / name for name in self.consumed}}

    def _observe_lineage(self, role, path):
        self.budget.checkpoint()
        self.lineage_snapshots[role] = (path, _lineage(self.scope, {role: path}))
        self.budget.checkpoint()

    def recheck_lineage(self):
        for role, (path, expected) in self.lineage_snapshots.items():
            self.budget.checkpoint()
            if _lineage(self.scope, {role: path}) != expected:
                raise AnalysisError("analysis input lineage changed after consumption")

    def observed_mark(self):
        # The whole report is an input, including restrictions on inventory
        # entries whose arrays were not selected for numerical analysis.
        return _join_marks(self.internal_mark, *self.artifact_marks,
                           *(snapshot[0] for _path, snapshot in self.lineage_snapshots.values()))

    def recheck(self):
        for item in list(self.consumed.values()):
            self.read(item)
        self.recheck_report()

    def recheck_report(self):
        raw, digest = self._read_report()
        if len(raw) != self.identity["bytes"] or digest != self.identity["blake3"]:
            raise AnalysisError("analysis source report changed before publication")
        # Detect replacement of the directory while its original FD was pinned.
        now, pinned = self.root.stat(follow_symlinks=False), os.fstat(self.fd)
        if (now.st_dev, now.st_ino) != (pinned.st_dev, pinned.st_ino):
            raise AnalysisError("analysis source directory changed before publication")


def _same_identity(left, right, label):
    if not isinstance(left, dict) or not isinstance(right, dict) or any(left.get(key) != right.get(key) for key in ("bytes", "blake3")):
        raise AnalysisError(label + " identity mismatch")


def _control_reply(reply, job):
    if (not isinstance(reply, dict) or reply.get("schema") != IPC_SCHEMA
            or reply.get("job") != job or reply.get("job_id") != job
            or reply.get("status") != "ok" or reply.get("model_mode") != "nexar-hf"
            or reply.get("outputs") != [] or not _no_authority(reply.get("authorization"))):
        raise AnalysisError(f"invalid recorded worker {job} response")


def _bind_worker_session(capture, run):
    """Require the same worker facts for the original and auxiliary captures."""
    settings, config = capture["settings"], run["configuration"]
    seed, device = settings.get("seed"), settings.get("device")
    if (not isinstance(seed, str) or not re.fullmatch(r"0|[1-9][0-9]{0,19}", seed)
            or int(seed) >= 2**64 or device not in ("cpu", "mps", "cuda")
            or seed != config.get("seed") or device != config.get("device")):
        raise AnalysisError("invalid or mismatched capture and campaign seed or device")
    _control_reply(capture.get("shutdown"), "shutdown")
    _control_reply(run.get("description"), "describe")
    _control_reply(run.get("shutdown"), "shutdown")
    original, loaded = capture["description"], run["description"]["description"]
    if original.get("model_type") != loaded.get("model_type"):
        raise AnalysisError("capture and campaign model types differ")
    if (not isinstance(original.get("input"), dict)
            or json.dumps(original["input"], sort_keys=True) != json.dumps(loaded.get("input"), sort_keys=True)):
        raise AnalysisError("capture and campaign input contracts differ")
    if loaded.get("model_type") == "badas3" and any(
        description.get("head_sidecars") is not True for description in (original, loaded)
    ):
        raise AnalysisError("BADAS3 predictions require negotiated head files")
    # Older workers omitted the actual device throughout. Once recorded, the
    # loaded device (including its ordinal) must agree across the whole run.
    if "device" in original or "device" in loaded:
        actual = loaded.get("device")
        if (not isinstance(actual, str) or not re.fullmatch(r"(cpu|mps|cuda)(?::[0-9]+)?", actual)
                or actual.partition(":")[0] != device or original.get("device") != actual):
            raise AnalysisError("capture and campaign worker devices differ")
    _selection(capture.get("tap_selection"))


def _bind(captured, fitted, campaign, alpha, *, split_role="heldout"):
    capture, fit, run = captured.document, fitted.document, campaign.document
    if fitted.method not in ("leace", "interchange"):
        raise AnalysisError("effect analysis requires a supported fitted intervention")
    if split_role == "train" and fitted.method != "leace":
        raise AnalysisError("edited training campaigns require a LEACE fitted intervention")
    if not fitted.controls:
        raise AnalysisError("effect analysis requires fitted random controls")
    if run.get("configuration", {}).get("split_role", "heldout") != split_role:
        raise AnalysisError("campaign split role does not match its analysis use")
    provenance = run.get("fit_bundle")
    if isinstance(provenance, dict) and "split_role" not in provenance:
        # Historical fitted campaigns only admitted held-out groups. No other
        # provenance field is relaxed when reading those reports.
        provenance = {**provenance, "split_role": "heldout"}
    if provenance != fitted.provenance(split_role=split_role):
        raise AnalysisError("campaign fitted-bundle provenance mismatch")
    if capture.get("split") != fitted.split or capture.get("tap") != fitted.tap:
        raise AnalysisError("capture and fit split or tap mismatch")
    if capture.get("model_identity_attested") is not False or capture.get("group_provenance_attested") is not False:
        raise AnalysisError("capture attestations are not supported")
    if capture.get("declared_model_weight_id") != fit.get("declared_model_weight_id"):
        raise AnalysisError("capture and fit declared model identity mismatch")
    inputs = fit.get("inputs")
    if not isinstance(inputs, dict):
        raise AnalysisError("fitted input identities are missing")
    _same_identity(captured.reference(capture.get("fit_inputs")), inputs.get("manifest"), "capture fit-input manifest")
    manifest, paths, split = _fit_manifest(captured.read(capture["fit_inputs"]), captured.root / capture["fit_inputs"]["name"])
    if split != fitted.split or manifest["tap"] != fitted.tap or manifest.get("tap_selection") != fitted.selection or manifest.get("model_weight_id") != fit.get("declared_model_weight_id"):
        raise AnalysisError("authenticated fit-input manifest disagrees with captured and fitted metadata")
    for role in ("latents", "targets"):
        descriptor = captured.reference(capture.get(role))
        if paths[role] != captured.root / descriptor["name"] or manifest[role]["blake3"] != descriptor["blake3"]:
            raise AnalysisError("authenticated fit-input manifest array identity mismatch")
        _same_identity(descriptor, inputs.get(role), "captured " + role)
        array = captured.array(descriptor)
        if list(array.shape) != inputs[role].get("shape") or array.dtype.str != inputs[role].get("dtype"):
            raise AnalysisError("captured fitting array contract mismatch")
        width = fitted.metadata[fitted.primary["u"]["name"]][1][0] if role == "latents" else fitted.rank
        if array.shape != (len(fitted.split["row_groups"]), width):
            raise AnalysisError("captured fitting array dimensions differ from the split or factor dimensions")
    config = run.get("configuration", {})
    _bind_worker_session(capture, run)
    if (config.get("tap") != fitted.tap or capture["tap_selection"] != fitted.selection
            or _selection(config.get("selection")) != fitted.selection):
        raise AnalysisError("capture, fit and campaign tap selection mismatch")
    if alpha not in _alphas(config.get("alphas")):
        raise AnalysisError("selected alpha was not run in the campaign")
    if config.get("initialization") != {"mode": "pretrained"}:
        raise AnalysisError("campaign initialization is not pretrained")
    capture_ids, campaign_ids = capture.get("identities", {}), run.get("identities", {})
    for key in ("worker_script_blake3", "checkpoint_config_blake3"):
        if capture_ids.get(key) != campaign_ids.get(key) or (key in capture_ids) != (key in campaign_ids):
            raise AnalysisError("capture and campaign worker or checkpoint configuration identity mismatch")
    if not isinstance(capture_ids.get("worker_script_blake3"), str) or not _DIGEST.fullmatch(capture_ids["worker_script_blake3"]):
        raise AnalysisError("capture worker identity is missing")
    taps = config.get("read_taps")
    if (not isinstance(taps, list) or not 1 <= len(taps) <= 256 or taps[0] != fitted.tap
            or len({_tap_name(tap).replace("/", "_").casefold() for tap in taps}) != len(taps)):
        raise AnalysisError("invalid campaign read taps")
    _, heads, selection = _validate_description(run["description"], fitted.tap, taps)
    _, capture_heads, capture_selection = _validate_description({"description": capture.get("description")}, fitted.tap, [fitted.tap], require_write=False)
    if heads != capture_heads or selection != capture_selection or selection != fitted.selection:
        raise AnalysisError("capture and campaign head contracts or tap selection mismatch")
    return heads


def _capture_rows(captured, fitted):
    """Authenticate both sides of the split before using any frame for exclusion."""
    rows = captured.document.get("rows")
    if not isinstance(rows, list) or not 1 <= len(rows) <= 256 or len(rows) != len(fitted.split["row_groups"]):
        raise AnalysisError("capture rows disagree with the fitted split")
    sources = captured.document.get("inputs", {}).get("frames")
    if not isinstance(sources, list) or len(sources) != len(rows):
        raise AnalysisError("capture input frames disagree with the row count")
    for index, (row, source) in enumerate(zip(rows, sources, strict=True)):
        if not isinstance(row, dict) or type(row.get("row")) is not int or row["row"] != index or row.get("group_id") != fitted.split["row_groups"][index]:
            raise AnalysisError("capture row identity differs from the fitted split")
        if row.get("job_id") != f"capture_{index:04d}":
            raise AnalysisError("capture prediction job differs from its row")
        if row.get("initialization") != {"mode": "pretrained"}:
            raise AnalysisError("capture row initialization is not pretrained")
        frame = captured.reference(row.get("frames"))
        if frame["name"] != f"worker/frames_{index:04d}.npy":
            raise AnalysisError("staged capture frame does not belong to its row")
        _same_identity(frame, source, "captured input frame")
        if type(source.get("bytes")) is not int or "bytes" not in row["frames"]:
            raise AnalysisError("invalid capture input byte count")
        # An unselected training row can hide a held-out duplicate. Read its
        # own pinned file even if another row already claims the same digest.
        array = captured.array(frame)
        if (source.get("dtype") != array.dtype.str or source.get("shape") != list(array.shape)
                or any(type(axis) is not int for axis in source["shape"])):
            raise AnalysisError("staged capture frame differs from its input type or shape")
        _validate_frames(array, captured.document["description"], np)
        del array
    return rows


def _cases(rows, campaign, fitted, *, require_unique_capture_row=False, split_role="heldout"):
    if split_role not in ("heldout", "train"):
        raise AnalysisError("analysis split role must be heldout or train")
    if campaign.document.get("configuration", {}).get("split_role", "heldout") != split_role:
        raise AnalysisError("case selection differs from the campaign split role")
    interchange = fitted.method == "interchange"
    if interchange and split_role != "heldout":
        raise AnalysisError("interchange analysis requires heldout base and source rows")
    eligible, other_digests, digest_groups = {}, set(), {}
    allowed_rows = set(fitted.split[split_role + "_rows"])
    for index, row in enumerate(rows):
        group, digest = row["group_id"], row["frames"]["blake3"]
        digest_groups.setdefault(digest, set()).add(group)
        if index not in allowed_rows:
            other_digests.add(digest)
        else:
            eligible.setdefault((group, digest), []).append(index)
    cases = campaign.document.get("cases")
    if not isinstance(cases, list) or not 1 <= len(cases) <= MAX_CASES:
        raise AnalysisError("invalid analysis campaign case count")

    def capture_row(value, group):
        frame = campaign.reference(value)
        digest = frame["blake3"]
        matches = eligible.get((group, digest), [])
        if digest in other_digests:
            raise AnalysisError("campaign frame bytes also occur in the opposite captured partition")
        if not matches:
            raise AnalysisError("campaign frame and group are absent from the selected captured partition")
        if (require_unique_capture_row or interchange) and len(matches) != 1:
            raise AnalysisError("activation diagnostics have ambiguous captured rows for the same frame and group")
        if len(digest_groups[digest]) != 1:
            raise AnalysisError("identical captured frame bytes have different declared groups")
        campaign.read(frame)
        return matches[0]

    selected, names = [], set()
    for case in cases:
        if not isinstance(case, dict):
            raise AnalysisError("invalid campaign case")
        name, group = _group(case.get("name")), _group(case.get("group_id"))
        if name.casefold() in names:
            raise AnalysisError("duplicate campaign case name")
        names.add(name.casefold())
        inputs = case.get("inputs", {})
        if not isinstance(inputs, dict):
            raise AnalysisError("campaign case inputs are missing")
        if not interchange and (case.get("source") is not None or "source_group_id" in case or "source_frames" in inputs):
            raise AnalysisError("LEACE analysis cannot use interchange sources")
        picked = {"name": name, "group_id": group, "capture_row": capture_row(inputs.get("frames"), group)}
        if interchange:
            if not isinstance(case.get("source"), dict):
                raise AnalysisError("interchange case requires a retained source inference")
            source_group = _group(case.get("source_group_id"))
            picked.update(source_group_id=source_group,
                          source_capture_row=capture_row(inputs.get("source_frames"), source_group))
        selected.append(picked)
    return cases, selected


def _factor_inputs(campaign, inputs, expected, fitted):
    if not isinstance(inputs, dict):
        raise AnalysisError("campaign factor inputs are missing")
    for role, descriptor in expected.items():
        staged = campaign.reference(inputs.get(role))
        actual = campaign.array(staged)
        original = fitted.array(fitted.root / descriptor["name"])
        if actual.dtype != original.dtype or actual.shape != original.shape or not np.array_equal(actual, original):
            raise AnalysisError("campaign factor differs from the authenticated fitted factor")


def _prediction_checker(run, fitted):
    """Match each consumed inference to one recorded request, including controls."""
    config = run.document["configuration"]
    per_job, total = config.get("output_quota_bytes"), config.get("total_output_quota_bytes")
    retained = run.document["usage"].get("retained_array_bytes")
    if (any(type(limit) is not int or not 1 <= limit <= MAX_OUTPUT_QUOTA_BYTES for limit in (per_job, total))
            or type(retained) is not int or retained > total
            or retained != sum(item["bytes"] for item in run.inventory.values())):
        raise AnalysisError("campaign output byte accounting mismatch")
    records = run.document.get("requests")
    # The producer also records the shared describe and shutdown requests.
    if not isinstance(records, list) or not 1 <= len(records) <= MAX_CAMPAIGN_FORWARDS + 2:
        raise AnalysisError("invalid campaign request inventory")
    requests = {}
    for record in records:
        job_id = record.get("job_id") if isinstance(record, dict) else None
        if not isinstance(job_id, str) or not job_id or job_id in requests:
            raise AnalysisError("missing or duplicate campaign request identity")
        quota = record.get("output_quota_bytes")
        if type(quota) is not int or not 0 <= quota <= min(per_job, total):
            raise AnalysisError("invalid recorded worker output quota")
        requests[job_id] = record
    for job in ("describe", "shutdown"):
        control = requests.pop(job, None)
        if (control is None or control.get("job") != job or control.get("inputs") != []
                or control.get("params") != {}):
            raise AnalysisError(f"invalid recorded worker {job} request")
    description = run.document["description"]["description"]
    mode = "badas3" if description.get("model_type") == "badas3" else "nexar-hf"
    heads = {head["name"] for head in description["heads"]}
    leaves = [tap.replace("/", "_") for tap in config["read_taps"]]
    leaves.extend("head." + name for name in heads)
    if len({leaf.casefold() for leaf in leaves}) != len(leaves):
        raise AnalysisError("campaign tap and prediction filenames collide")

    def check(response, frames, dose=None, factors=None):
        job = "infer" if factors is None else "infer-edit"
        if (not isinstance(response, dict) or response.get("schema") != IPC_SCHEMA
                or response.get("job") != job or response.get("status") != "ok"
                or response.get("model_mode") != mode
                or response.get("initialization") != {"mode": "pretrained"}):
            raise AnalysisError("campaign prediction requires a successful matching inference")
        if not _no_authority(response.get("authorization")):
            raise AnalysisError("invalid prediction authorization")
        if (("device" in response) != ("device" in description)
                or response.get("device") != description.get("device")):
            raise AnalysisError("campaign inference device differs from the loaded worker")
        job_id = response.get("job_id")
        request = requests.pop(job_id, None) if isinstance(job_id, str) else None
        if request is None or request.get("job") != job or request.get("inputs") != [frames]:
            raise AnalysisError("campaign prediction job differs from its recorded input")
        params = request.get("params")
        fields = {"seed", "init", "init_seed", "tap_layers"}
        if factors is not None:
            fields.update(("tap", "alpha", "edit"))
        if not isinstance(params, dict):
            raise AnalysisError("missing campaign prediction parameters")
        if mode == "badas3":
            # Before device reporting, the client could negotiate sidecars
            # after request logging. An explicit opt-out was never valid.
            if "head_sidecars" in params or "device" in description:
                fields.add("head_sidecars")
                if params.get("head_sidecars") is not True:
                    raise AnalysisError("BADAS3 prediction request requires head files")
            if (("speed_source" in response or "device" in description)
                    and response.get("speed_source") != "head"):
                raise AnalysisError("campaign prediction requires head-conditioned speed")
        if (set(params) != fields or params.get("seed") != config.get("seed")
                or params.get("init") != "pretrained" or params.get("init_seed") != "0"
                or params.get("tap_layers") != config.get("read_taps")):
            raise AnalysisError("campaign prediction request settings differ from the run")
        outputs = response.get("outputs")
        if (not isinstance(outputs, list) or len(outputs) != len(leaves)
                or not isinstance(response.get("heads"), dict) or set(response["heads"]) != heads):
            raise AnalysisError("invalid prediction output inventory")
        names = {f"{job_id}.{leaf}.npy" for leaf in leaves}
        size = 0
        for item in outputs:
            stored = run.reference(item)
            if item.get("bytes") != stored["bytes"] or stored["name"] not in names:
                raise AnalysisError("prediction files differ from the requested taps and heads")
            names.remove(stored["name"])
            size += stored["bytes"]
        if size > request["output_quota_bytes"]:
            raise AnalysisError("campaign prediction exceeds its recorded output quota")
        if factors is None:
            if "edit" in response:
                raise AnalysisError("unexpected edit on an unedited prediction")
            return
        receipt = response.get("edit")
        if (not isinstance(receipt, dict) or params.get("edit") != factors
                or params.get("tap") != fitted.tap or receipt.get("tap") != fitted.tap
                or type(params.get("alpha")) not in (int, float) or params["alpha"] != dose
                or type(receipt.get("alpha")) not in (int, float) or receipt["alpha"] != dose):
            raise AnalysisError("campaign prediction edit differs from its request or dose")
        selection = {key: receipt[key] for key in ("output_path", "invocation") if key in receipt}
        expected = _edit_digest({"tap": fitted.tap, "alpha": dose, "edit": factors}, fitted.selection)
        if (receipt.get("blake3") != expected
                or json.dumps(selection, sort_keys=True) != json.dumps(fitted.selection, sort_keys=True)):
            raise AnalysisError("campaign edit receipt differs from the selected fitted intervention")

    return check


def _observation(arm, alpha, check, frames, factors, zero, baseline):
    observations = arm.get("observations")
    if not isinstance(observations, list) or not 1 <= len(observations) <= 64:
        raise AnalysisError("invalid campaign observation count")
    matches = [row for row in observations if isinstance(row, dict) and type(row.get("alpha")) in (int, float) and row["alpha"] == alpha]
    if len(matches) != 1:
        raise AnalysisError("selected dose is missing or duplicated in an arm")
    observation = matches[0]
    check(observation.get("response"), frames, alpha, factors)
    controls = arm["controls"]
    check(controls["zero_edit"]["response"], frames, 1., {**factors, "u": zero})
    check(controls["self_anchor"]["response"], frames, 1., {**factors, "anchor": baseline})
    return observation


def _campaign_observations(run, fitted, cases, alpha, budget):
    """Bind factor data and selected-dose receipts before numerical summaries."""
    check = _prediction_checker(run, fitted)
    zero_desc = run.inventory.get("zero_u.npy")
    if zero_desc is None:
        raise AnalysisError("campaign zero-edit factor is missing")
    zero_factor = run.array(zero_desc)
    expected_u_shape = fitted.array(fitted.root / fitted.primary["u"]["name"]).shape
    if (
        zero_factor.dtype.kind != "f"
        or zero_factor.shape != expected_u_shape
        or not np.isfinite(zero_factor).all()
        or np.any(zero_factor != 0)
    ):
        raise AnalysisError("campaign zero-edit factor is not a matched zero matrix")
    zero = _input_descriptor(zero_desc)
    observations = []
    for case in cases:
        budget.checkpoint()
        expected = dict(fitted.primary)
        if fitted.method == "leace":
            expected["anchor"] = fitted.anchor
        # Interchange anchors are the observed source tensors. Their identity
        # and values are bound to the source capture by activation validation.
        _factor_inputs(run, case["inputs"], expected, fitted)
        frames = case["inputs"]["frames"]
        check(case["baseline"], frames)
        if fitted.method == "interchange":
            check(case["source"], case["inputs"]["source_frames"])
        tap_name = case["baseline"]["job_id"] + "." + fitted.tap.replace("/", "_") + ".npy"
        baseline_desc = run.inventory.get(tap_name)
        if baseline_desc is None:
            raise AnalysisError("campaign baseline tap is missing")
        baseline_arr = run.array(baseline_desc)
        if (
            baseline_arr.dtype.kind != "f"
            or baseline_arr.ndim < 1
            or baseline_arr.shape[-1] != expected_u_shape[0]
            or not np.isfinite(baseline_arr).all()
        ):
            raise AnalysisError("campaign baseline tap is invalid or incompatible with fitted factors")
        baseline = _input_descriptor(baseline_desc)
        factors = {role: case["inputs"][role] for role in ("u", "v", "anchor")}
        primary = _observation(case, alpha, check, frames, factors, zero, baseline)
        arms = case.get("control_arms")
        if not isinstance(arms, list) or len(arms) != len(fitted.controls):
            raise AnalysisError("campaign random-control inventory differs from the fit")
        controls = []
        for arm, expected in zip(arms, fitted.controls, strict=True):
            if arm.get("name") != expected["name"] or arm.get("kind") != "random":
                raise AnalysisError("campaign random-control names or order differ from the fit")
            factors = {role: fitted.inventory[expected[role].name] for role in ("u", "v")}
            _factor_inputs(run, arm.get("inputs"), factors, fitted)
            edit = {**arm["inputs"], "anchor": case["inputs"]["anchor"]}
            controls.append(_observation(arm, alpha, check, frames, edit, zero, baseline))
        observations.append((primary, controls))
    return observations


def _training_runs(paths, captured, rows, fitted, alpha, atol, rtol, mark, budget, stack):
    """Authenticate separate training campaigns and require complete coverage."""
    result, seen = [], set()
    for index, path in enumerate(paths):
        budget.checkpoint()
        run = _Bundle(path, CAMPAIGN_SCHEMA, budget, stack, mark)
        _bind(captured, fitted, run, alpha, split_role="train")
        cases, selected = _cases(rows, run, fitted, require_unique_capture_row=True, split_role="train")
        for case in selected:
            if case["capture_row"] in seen:
                raise AnalysisError("edited training campaigns duplicate a captured training row")
            seen.add(case["capture_row"])
        observations = _campaign_observations(run, fitted, cases, alpha, budget)
        activations = collect_activation_data(
            captured, fitted, run, rows, cases, selected, observations,
            alpha=alpha, atol=atol, rtol=rtol, split_role="train", checkpoint=budget.checkpoint,
        )
        result.append({"bundle": run, "cases": cases, "selected": selected, "observations": observations,
                       "input_role": "training_campaign_" + str(index),
                       "activation_checks": activations["diagnostics"]})
        del activations
    if paths and seen != set(fitted.split["train_rows"]):
        raise AnalysisError("edited training campaigns must cover every captured training row exactly once")
    return result


def _edited_training_readout(captured, readout, fitted, rows, training_runs, natural, budget):
    if not training_runs:
        return None, []
    train_rows = fitted.split["train_rows"]
    width = natural["train_latents"].shape[1]
    shape = (len(train_rows), 1 + len(fitted.controls), width)
    other_bytes = sum(natural[key].nbytes for key in (
        "train_latents", "train_targets", "heldout_latents", "heldout_targets", "edited_heldout_latents",
    ))
    if math.prod(shape) * 8 + other_bytes > MAX_ARRAY_BYTES:
        raise AnalysisError("edited training readout exceeds the aggregate numerical input byte bound")
    edited = np.empty(shape, dtype=np.float64)
    positions = {row: index for index, row in enumerate(train_rows)}
    checks = []
    for item in training_runs:
        budget.checkpoint()
        data = collect_readout_data(
            captured, readout, fitted, item["bundle"], rows, item["cases"], item["selected"], item["observations"],
            split_role="train", checkpoint=budget.checkpoint,
        )
        for case_index, picked in enumerate(item["selected"]):
            edited[positions[picked["capture_row"]]] = data["edited_selected_latents"][case_index]
        checks.append({"input_role": item["input_role"], **data["diagnostics"]})
        del data
    return edited, checks


def _head(bundle, response, name, declaration):
    entry = response.get("heads", {}).get(name)
    if (not isinstance(entry, dict) or entry.get("kind") != declaration["kind"]
            or entry.get("shape") != declaration["output_shape"]
            or any(type(n) is not int for n in entry["shape"])):
        raise AnalysisError("prediction head contract mismatch: " + name)
    prefix = "worker/" if bundle.prefix == "capture" else ""
    output = entry.get("output")
    if not isinstance(output, dict) or output.get("name") != f"{prefix}{response['job_id']}.head.{name}.npy":
        raise AnalysisError("prediction head does not belong to its inference job: " + name)
    if bundle.prefix == "campaign":
        outputs = response.get("outputs")
        if output not in outputs:
            raise AnalysisError("prediction head is absent from its response inventory")
    array = bundle.array(output)
    if list(array.shape) != declaration["output_shape"] or not array.size:
        raise AnalysisError("prediction head array has an empty or inconsistent shape")
    return array


def _controls(campaign, controls, baseline, name, declaration, config):
    if not isinstance(controls, dict) or set(controls) != {"zero_edit", "self_anchor"}:
        raise AnalysisError("matched intervention controls are missing")
    zero, anchor = controls["zero_edit"], controls["self_anchor"]
    if zero.get("bit_identical") is not True or anchor.get("allclose") is not True:
        raise AnalysisError("matched intervention controls did not pass")
    actual = _head(campaign, zero.get("response"), name, declaration)
    if actual.dtype != baseline.dtype or actual.tobytes() != baseline.tobytes():
        raise AnalysisError("zero-edit prediction differs from baseline")
    actual = _head(campaign, anchor.get("response"), name, declaration)
    atol, rtol = anchor.get("atol"), anchor.get("rtol")
    configured = config.get("self_anchor_atol"), config.get("self_anchor_rtol")
    if any(type(value) not in (int, float) or not 0 <= value <= 1 for value in (atol, rtol, *configured)):
        raise AnalysisError("invalid self-anchor tolerances")
    if (atol, rtol) != configured or not _within_baseline_tolerance(actual, baseline, atol, rtol, np):
        raise AnalysisError("self-anchor prediction differs from baseline")


def _encode(value, maximum, checkpoint):
    result = bytearray()
    for chunk in json.JSONEncoder(sort_keys=True, indent=2, allow_nan=False).iterencode(value):
        checkpoint()
        raw = chunk.encode("utf-8")
        if len(raw) + len(result) + 1 > maximum:
            raise AnalysisError("analysis output exceeds its metadata byte quota")
        result.extend(raw)
    result.append(10)
    return bytes(result)


def _manifold_diagnostics(activations, fitted, selected, ridge, checkpoint):
    edited = activations["edited_pooled"]
    case_count, arm_count, width = edited.shape
    result = assess_manifold(
        activations["train_pooled"], activations["natural_heldout_pooled"],
        edited.reshape(case_count * arm_count, width), covariance_ridge=ridge,
        quantile=.99, checkpoint=checkpoint,
    )
    arm_names = ["primary", *[arm["name"] for arm in fitted.controls]]
    distances = np.asarray(result["edited_distances"]).reshape(case_count, arm_count)
    in_domain = np.asarray(result["edited_in_domain"], dtype=bool).reshape(case_count, arm_count)
    result["layout"] = {"order": "case_then_arm", "case_names": [row["name"] for row in selected],
                        "arm_names": arm_names}
    result["calibration"] = {"source": "all_captured_heldout_rows",
                             "capture_rows": fitted.split["heldout_rows"]}
    result["arms"] = [{
        "name": name, "distances": distances[:, index].tolist(),
        "in_domain": in_domain[:, index].tolist(),
        "outlier_count": int(np.count_nonzero(~in_domain[:, index])),
        "outlier_fraction": float(np.mean(~in_domain[:, index])),
    } for index, name in enumerate(arm_names)]
    # Paired estimators require exactly the same cases in all arms. Filtering
    # each arm independently would change the estimand and break the pairing.
    common = np.all(in_domain, axis=1)
    retained = np.flatnonzero(common).tolist()
    result["common_subset"] = {
        "rule": "primary_and_every_random_arm_in_domain", "case_mask": common.tolist(),
        "case_indices": retained, "case_names": [selected[index]["name"] for index in retained],
        "case_count": len(retained),
        "group_count": len({selected[index].get("inference_group_id", selected[index]["group_id"])
                            for index in retained}),
        "conditioning": "post_intervention_descriptive_subset",
    }
    if fitted.method == "interchange":
        result["common_subset"]["group_basis"] = "full_campaign_base_source_components"
    result["limitations"].append(
        "Filtering conditions on edited states; filtered bounds describe that subset and do not establish causal robustness."
    )
    return result, retained


def _analyze(*, capture, fit_bundle, campaign, out_dir, mark, alpha, effect_floor, pairing_unit, aa_arm,
             reprobe_ridge_alpha, reprobe_shuffle_groups, token_sample_size, token_seed,
             activation_atol, activation_rtol, manifold_covariance_ridge,
             readout_captures, readout_ridge_alpha, readout_training_campaigns,
             wall_time_s, input_quota_bytes, output_quota_bytes):
    if type(wall_time_s) not in (int, float) or not math.isfinite(wall_time_s) or not 0 < wall_time_s <= 3600:
        raise AnalysisError("wall_time_s must be positive and at most one hour")
    for value in (input_quota_bytes, output_quota_bytes):
        if type(value) is not int or not 0 < value <= MAX_QUOTA_BYTES:
            raise AnalysisError("analysis byte quotas must be positive integers at most 16 GiB")
    if type(alpha) not in (int, float) or not math.isfinite(alpha) or not 0 <= alpha <= 1:
        raise AnalysisError("selected alpha must be finite and between zero and one")
    if type(effect_floor) not in (int, float) or not math.isfinite(effect_floor) or effect_floor <= 0:
        raise AnalysisError("effect_floor must be finite and positive")
    if pairing_unit not in ("group", "clip") or type(aa_arm) is not int or aa_arm < 0:
        raise AnalysisError("invalid pairing unit or random A/A arm")
    if reprobe_ridge_alpha is not None:
        if type(reprobe_ridge_alpha) not in (int, float) or not math.isfinite(reprobe_ridge_alpha) or reprobe_ridge_alpha < 0:
            raise AnalysisError("re-probe ridge alpha must be finite and nonnegative")
        if alpha != 1:
            raise AnalysisError("pooled erasure re-probes require the full-erasure dose alpha=1")
    if reprobe_shuffle_groups is not None:
        if reprobe_ridge_alpha is None or not isinstance(reprobe_shuffle_groups, dict) or not 1 <= len(reprobe_shuffle_groups) <= 256:
            raise AnalysisError("re-probe group shuffle requires an enabled probe and a bounded group mapping")
        reprobe_shuffle_groups = {_group(key): _group(value) for key, value in reprobe_shuffle_groups.items()}
    if not isinstance(readout_captures, (list, tuple)) or len(readout_captures) > 8:
        raise AnalysisError("readout_captures must be a list of at most eight capture reports")
    if not isinstance(readout_training_campaigns, (list, tuple)) or len(readout_training_campaigns) > 8:
        raise AnalysisError("readout_training_campaigns must be a list of at most eight campaign reports")
    if readout_training_campaigns and not readout_captures:
        raise AnalysisError("edited training campaigns require at least one readout capture")
    if readout_captures:
        if (type(readout_ridge_alpha) not in (int, float)
                or not math.isfinite(readout_ridge_alpha) or readout_ridge_alpha < 0):
            raise AnalysisError("readout captures require an explicit finite nonnegative readout_ridge_alpha")
    elif readout_ridge_alpha is not None:
        raise AnalysisError("readout_ridge_alpha requires at least one readout capture")
    activation_requested = bool(readout_captures) or any(value is not None for value in (
        activation_atol, activation_rtol, token_sample_size, manifold_covariance_ridge,
    ))
    if activation_requested and any(
        type(value) not in (int, float) or not math.isfinite(value) or not 0 <= value <= 1
        for value in (activation_atol, activation_rtol)
    ):
        raise AnalysisError("activation diagnostics require explicit finite activation_atol and activation_rtol between zero and one")
    if token_sample_size is not None:
        if type(token_sample_size) is not int or not 1 <= token_sample_size <= 64:
            raise AnalysisError("token_sample_size must be an integer between one and 64")
        if reprobe_ridge_alpha is None:
            raise AnalysisError("token diagnostics require an enabled fixed-ridge erasure re-probe")
    if type(token_seed) is not int or not 0 <= token_seed < 2**64:
        raise AnalysisError("token_seed must be an unsigned 64-bit integer")
    if manifold_covariance_ridge is not None and (
        type(manifold_covariance_ridge) not in (int, float)
        or not math.isfinite(manifold_covariance_ridge) or manifold_covariance_ridge <= 0
    ):
        raise AnalysisError("manifold_covariance_ridge must be finite and positive")
    budget = _Budget(wall_time_s, input_quota_bytes)
    out_dir = Path(out_dir)
    with ExitStack() as stack:
        captured = _Bundle(capture, CAPTURE_SCHEMA, budget, stack, mark)
        run = _Bundle(campaign, CAMPAIGN_SCHEMA, budget, stack, mark)
        fitted = FittedBundle(fit_bundle, mark=mark, deadline=budget.deadline, byte_quota=max(1, input_quota_bytes - budget.used))
        budget.charge(fitted.report_identity["bytes"] + sum(item["bytes"] for item in fitted.inventory.values()))
        interchange = fitted.method == "interchange"
        if interchange:
            if not activation_requested:
                raise AnalysisError("interchange analysis requires explicit activation_atol and activation_rtol")
            if reprobe_ridge_alpha is not None or token_sample_size is not None or readout_training_campaigns:
                raise AnalysisError("interchange does not support erasure probes or edited-training refits")
        heads = _bind(captured, fitted, run, alpha)
        rows = _capture_rows(captured, fitted)
        cases, selected = _cases(
            rows, run, fitted, require_unique_capture_row=reprobe_ridge_alpha is not None or activation_requested,
        )
        interchange_pairing = None
        if interchange:
            interchange_pairing = interchange_group_components(
                [case["group_id"] for case in selected], [case["source_group_id"] for case in selected],
            )
            for case, component in zip(selected, interchange_pairing["case_component_ids"], strict=True):
                case["inference_group_id"] = component
        if aa_arm >= len(fitted.controls):
            raise AnalysisError("random A/A arm is outside the fitted control inventory")
        observations = _campaign_observations(run, fitted, cases, alpha, budget)
        activations = None
        if activation_requested:
            activations = collect_activation_data(
                captured, fitted, run, rows, cases, selected, observations,
                alpha=alpha, atol=activation_atol, rtol=activation_rtol,
                include_tokens=token_sample_size is not None, checkpoint=budget.checkpoint,
            )
        training_runs = _training_runs(
            readout_training_campaigns, captured, rows, fitted, alpha, activation_atol, activation_rtol, mark, budget, stack,
        )
        readout_bundles, readout_retention, readout_names = [], [], set()
        for path in readout_captures:
            budget.checkpoint()
            readout = _Bundle(path, CAPTURE_SCHEMA, budget, stack, mark)
            _bind_worker_session(readout.document, run.document)
            _capture_rows(readout, fitted)
            data = collect_readout_data(
                captured, readout, fitted, run, rows, cases, selected, observations,
                checkpoint=budget.checkpoint,
            )
            tap = readout.document["tap"]
            if tap.casefold() in readout_names:
                raise AnalysisError("readout captures must select different tap names")
            readout_names.add(tap.casefold())
            edited_train, training_checks = _edited_training_readout(captured, readout, fitted, rows, training_runs, data, budget)
            probe = assess_probe_retention(
                data["train_latents"], data["train_targets"], data["heldout_latents"], data["heldout_targets"],
                data["edited_heldout_latents"], train_groups=data["train_groups"],
                heldout_groups=data["heldout_groups"], ridge_alpha=readout_ridge_alpha,
                rank_rtol=fitted.document["settings"]["rank_rtol"],
                arm_names=["primary", *[arm["name"] for arm in fitted.controls]], checkpoint=budget.checkpoint,
                edited_train_latents=edited_train,
            )
            probe["edited_checkpoint_taps_verified"] = True
            if edited_train is not None:
                probe["refitted"]["edited_training_checkpoint_taps_verified"] = True
                probe["refitted"]["training_capture_rows"] = fitted.split["train_rows"]
            readout_retention.append({
                "tap": tap, "tap_selection": readout.document["tap_selection"],
                "capture": readout.identity, "checks": data["diagnostics"], "probe": probe,
                "training_checks": training_checks,
            })
            readout_bundles.append(readout)
            del data, edited_train
        manifold, in_domain_cases = None, None
        if manifold_covariance_ridge is not None:
            manifold, in_domain_cases = _manifold_diagnostics(
                activations, fitted, selected, manifold_covariance_ridge, budget.checkpoint,
            )
        results = {}
        config = run.document["configuration"]
        for name, declaration in heads.items():
            shape = tuple(declaration["output_shape"])
            train_rows = fitted.split["train_rows"]
            if math.prod(shape) * len(train_rows) * 8 > MAX_ARRAY_BYTES:
                raise AnalysisError("training prediction matrix exceeds its array byte bound")
            train = np.empty((len(train_rows), *shape), dtype=np.float64)
            for index, row in enumerate(train_rows):
                budget.checkpoint()
                train[index] = _head(captured, rows[row], name, declaration)
            normalization = train_head_variance(train)
            normalization["mean"] = normalization["mean"].tolist()
            del train
            primary_effects, random_effects = [], []
            for case, picked, (primary, control_observations) in zip(cases, selected, observations, strict=True):
                budget.checkpoint()
                baseline = _head(run, case["baseline"], name, declaration)
                captured_baseline = _head(captured, rows[picked["capture_row"]], name, declaration)
                if baseline.dtype != captured_baseline.dtype or baseline.tobytes() != captured_baseline.tobytes():
                    raise AnalysisError("campaign baseline differs from the captured heldout prediction")
                del captured_baseline
                if interchange:
                    source = _head(run, case["source"], name, declaration)
                    captured_source = _head(captured, rows[picked["source_capture_row"]], name, declaration)
                    if source.dtype != captured_source.dtype or source.tobytes() != captured_source.tobytes():
                        raise AnalysisError("campaign source differs from the captured heldout prediction")
                    del source, captured_source
                arms = [case, *case["control_arms"]]
                effects = []
                for arm, observation in zip(arms, [primary, *control_observations], strict=True):
                    _controls(run, arm.get("controls"), baseline, name, declaration, config)
                    edited = _head(run, observation["response"], name, declaration)
                    # Scalar summaries in report.json are deliberately not the
                    # source of measurements: derive each effect from bytes.
                    effect = normalized_head_effects(baseline[None, ...], edited[None, ...], variance=normalization["variance"])
                    effects.append(float(effect[0]))
                primary_effects.append(effects[0])
                random_effects.append(effects[1:])
            def compare(case_indices=None):
                indices = list(range(len(selected))) if case_indices is None else case_indices
                primary_subset = [primary_effects[index] for index in indices]
                random_subset = [random_effects[index] for index in indices]
                if interchange:
                    return compare_interchange_effects(
                        primary_subset, random_subset, effect_floor=effect_floor,
                        base_groups=[case["group_id"] for case in selected],
                        source_groups=[case["source_group_id"] for case in selected],
                        case_indices=case_indices, pairing_unit=pairing_unit, aa_arm=aa_arm,
                    )
                return compare_effects(
                    primary_subset, random_subset, effect_floor=effect_floor,
                    group_ids=[selected[index]["group_id"] for index in indices],
                    pairing_unit=pairing_unit, aa_arm=aa_arm,
                )

            results[name] = {"normalization": normalization, "comparison": compare()}
            if in_domain_cases is not None:
                results[name]["in_domain_comparison"] = compare(in_domain_cases) if in_domain_cases else None
                results[name]["in_domain_comparison_unavailable_reason"] = (
                    None if in_domain_cases else "no_cases_in_common_in_domain_subset"
                )
        pooled_reprobe = None
        if reprobe_ridge_alpha is not None:
            try:
                from .nexar_wm_reprobe import ReprobeError, assess_pooled_erasure
            except ImportError:
                from nexar_wm_reprobe import ReprobeError, assess_pooled_erasure
            budget.checkpoint()
            latents = captured.array(captured.document["latents"])
            targets = captured.array(captured.document["targets"])
            train_rows = fitted.split["train_rows"]
            # Repeated campaign cases do not duplicate the same captured row
            # in this descriptive probe score. Distinct windows remain rows.
            heldout_rows = sorted({case["capture_row"] for case in selected})
            try:
                pooled_reprobe = assess_pooled_erasure(
                    latents[train_rows], targets[train_rows], latents[heldout_rows], targets[heldout_rows],
                    u=fitted.array(fitted.root / fitted.primary["u"]["name"]),
                    v=fitted.array(fitted.root / fitted.primary["v"]["name"]),
                    anchor=fitted.array(fitted.root / fitted.anchor["name"]),
                    scale=fitted.array(fitted.root / fitted.document["normalization"]["scale"]["name"]),
                    train_groups=[fitted.split["row_groups"][index] for index in train_rows],
                    heldout_groups=[fitted.split["row_groups"][index] for index in heldout_rows],
                    ridge_alpha=reprobe_ridge_alpha, rank_rtol=fitted.document["settings"]["rank_rtol"],
                    random_controls=[{
                        "name": arm["name"], "u": fitted.array(arm["u"]), "v": fitted.array(arm["v"]),
                    } for arm in fitted.controls],
                    shuffle_group_permutation=reprobe_shuffle_groups,
                    observed_heldout_erased=(activations["observed_heldout_pooled"] if activations is not None else None),
                    checkpoint=budget.checkpoint,
                )
            except ReprobeError as error:
                raise AnalysisError(str(error)) from None
            pooled_reprobe["heldout_capture_rows"] = heldout_rows
            pooled_reprobe["edited_checkpoint_taps_verified"] = activations is not None
            if activations is not None:
                pooled_reprobe["settings"]["primary_heldout_erasure_source"] = "authenticated_retained_edited_taps"
                pooled_reprobe["settings"]["observed_heldout_erasure_parity_verified"] = True
                pooled_reprobe["scope"] = (
                    "fixed-ridge conditional diagnostics with analytic training/random erasure and "
                    "authenticated primary held-out edited taps checked against the affine edit; "
                    "no validation-selected probe or causal-use verdict"
                )
            budget.checkpoint()
        token_reprobe = None
        if token_sample_size is not None:
            train_rows = fitted.split["train_rows"]
            heldout_rows = activations["heldout_capture_rows"]
            token_reprobe = assess_token_erasure(
                activations["train_tokens"], activations["train_targets"],
                activations["heldout_tokens"], activations["heldout_targets"],
                u=fitted.array(fitted.root / fitted.primary["u"]["name"]),
                v=fitted.array(fitted.root / fitted.primary["v"]["name"]),
                anchor=fitted.array(fitted.root / fitted.anchor["name"]),
                scale=fitted.array(fitted.root / fitted.document["normalization"]["scale"]["name"]),
                train_groups=[fitted.split["row_groups"][index] for index in train_rows],
                heldout_groups=[fitted.split["row_groups"][index] for index in heldout_rows],
                ridge_alpha=reprobe_ridge_alpha, rank_rtol=fitted.document["settings"]["rank_rtol"],
                sample_size=token_sample_size, seed=token_seed,
                shuffle_group_permutation=reprobe_shuffle_groups,
                observed_heldout_tokens=activations["observed_heldout_tokens"], checkpoint=budget.checkpoint,
            )
            token_reprobe["heldout_capture_rows"] = heldout_rows
            token_reprobe["edited_checkpoint_taps_verified"] = True
            token_reprobe["heldout_source"] = "authenticated_retained_edited_taps"
            budget.checkpoint()
        paths = {**captured.lineage_paths("capture"), **run.lineage_paths("campaign"), **fitted.lineage_paths}
        auxiliary_bundles = [("readout_" + str(index), readout) for index, readout in enumerate(readout_bundles)]
        auxiliary_bundles.extend((item["input_role"], item["bundle"]) for item in training_runs)
        readout_marks = []
        for role, readout in auxiliary_bundles:
            paths.update(readout.lineage_paths(role))
            readout.recheck_lineage()
            readout_marks.append(readout.observed_mark())
        captured.recheck_lineage()
        run.recheck_lineage()
        sidecar_mark, sources = _lineage(mark, paths)
        derived_mark = fitted.join_mark(_join_marks(
            sidecar_mark, captured.observed_mark(), run.observed_mark(), *readout_marks,
        ))
        report = {
            "schema": ANALYSIS_SCHEMA, "method": fitted.method, "tap": fitted.tap, "tap_selection": fitted.selection,
            "inputs": {"capture": captured.identity, "fit_bundle": fitted.report_identity, "campaign": run.identity,
                       **{role: readout.identity for role, readout in auxiliary_bundles}},
            "authenticated_artifacts": {
                "capture": captured.consumed, "fit_bundle": fitted.inventory, "campaign": run.consumed,
                **{role: readout.consumed for role, readout in auxiliary_bundles},
            },
            "settings": {"alpha": float(alpha), "effect_floor": float(effect_floor), "pairing_unit": pairing_unit,
                         "aa_arm": aa_arm, "aa_arm_name": fitted.controls[aa_arm]["name"],
                         "reprobe_ridge_alpha": reprobe_ridge_alpha, "reprobe_shuffle_groups": reprobe_shuffle_groups,
                         "token_sample_size": token_sample_size, "token_seed": str(token_seed),
                         "activation_atol": activation_atol, "activation_rtol": activation_rtol,
                         "manifold_covariance_ridge": manifold_covariance_ridge,
                         "readout_capture_count": len(readout_bundles), "readout_ridge_alpha": readout_ridge_alpha,
                         "readout_training_campaign_count": len(training_runs),
                         "wall_time_s": float(wall_time_s), "input_quota_bytes": input_quota_bytes,
                         "output_quota_bytes": output_quota_bytes, "analysis_choices_preregistered": False},
            "split": fitted.split, "cases": selected, "heads": results, "pooled_reprobe": pooled_reprobe,
            "activation_checks": activations["diagnostics"] if activations is not None else None,
            "interchange_pairing": interchange_pairing,
            "interchange_doses": activations["interchange_readout"] if interchange else None,
            "token_reprobe": token_reprobe, "manifold": manifold,
            "readout_retention": readout_retention,
            "training_campaigns": [{"input_role": item["input_role"], "cases": item["selected"],
                                    "activation_checks": item["activation_checks"]} for item in training_runs],
            "checks": {"capture_fit_campaign_bound": True, "heldout_frame_membership_checked": True,
                       "training_frame_overlap_absent": True, "heldout_baseline_predictions_match": True,
                       "fitted_factor_values_checked": True, "head_controls_rechecked": True,
                       "edited_checkpoint_taps_verified": activations is not None,
                       "heldout_source_membership_checked": interchange,
                       "heldout_source_predictions_match": interchange,
                       "source_anchor_activations_verified": interchange,
                       "token_level_erasure_verified": False},
            "model_identity_attested": False, "group_provenance_attested": False,
            "mark": derived_mark, "declared_dataset_scope": mark, "lineage_sources": sources,
            "authorization": _authorization(), "causal_use_verdict": None,
            "limitations": [
                "Bounds condition on fitted factors, training normalization and the fixed random draws.",
                "Declared groups are not proof of independent recordings; repeated groups are never independent clips.",
                "Each endpoint is one-sided 95%; their central interval is 90%, without simultaneous or post-selection coverage.",
                "Worker statistics implement the N38a-08 formula; native canonical estimator parity is not verified.",
                "Optional pooled re-probes are conditional diagnostics with fixed ridge, without validation selection or group-bootstrap uncertainty.",
                "Optional token checks cover sampled positions only, use analytic training erasure and do not certify global erasure.",
                "Optional manifold filtering is descriptive post-intervention conditioning, without a coverage guarantee.",
                "Readout retention includes frozen probes and optional edited-training refits; low scores cannot exclude nonlinear or unmeasured code, and tap execution order is not attested.",
                "Interchange readouts are uncalibrated; observed effects and interpolation residuals do not establish lawful physical slopes or scene-matched doses.",
                "Nuisance separation, lawful interchange, self-repair and a frozen complete protocol remain required for causal-use verdicts.",
            ],
            "scope": "held-out " + fitted.method + " effect observations and conditional paired bounds; no causal-use verdict",
        }
        def recheck_lineage():
            budget.checkpoint()
            current_mark, current_sources = _lineage(mark, paths)
            if current_mark != sidecar_mark or current_sources != sources:
                raise AnalysisError("analysis input lineage changed before publication")

        maximum = min(MAX_METADATA_BYTES, output_quota_bytes)
        sidecar = _encode({**derived_mark, "parents": [value["blake3"] for value in report["inputs"].values()]}, maximum, budget.checkpoint)
        payload = _encode(report, maximum - len(sidecar), budget.checkpoint)
        out_dir.mkdir(mode=0o700, parents=True, exist_ok=False)
        pending = out_dir / "analysis.pending.json"
        with pending.open("xb") as handle:
            handle.write(payload)
        with (out_dir / "analysis.json.mark.json").open("xb") as handle:
            handle.write(sidecar)
        captured.recheck()
        run.recheck()
        fitted.recheck()
        for _role, readout in auxiliary_bundles:
            readout.recheck()
        # Check bounded metadata again after the potentially longer array scan.
        captured.recheck_report()
        run.recheck_report()
        captured.recheck_lineage()
        run.recheck_lineage()
        for _role, readout in auxiliary_bundles:
            readout.recheck_report()
            readout.recheck_lineage()
        recheck_lineage()
        for path, expected in ((pending, payload), (out_dir / "analysis.json.mark.json", sidecar)):
            fd = _open_regular(path)
            try:
                if os.fstat(fd).st_size != len(expected):
                    raise AnalysisError("analysis output changed before publication")
            except BaseException:
                os.close(fd)
                raise
            current, digest = _snapshot(fd, deadline=budget.deadline)
            if len(current) != len(expected) or digest != hash_bytes(expected):
                raise AnalysisError("analysis output changed before publication")
        budget.checkpoint()
        os.link(pending, out_dir / "analysis.json")
        try:
            pending.unlink()
        except OSError:
            pass
        return report


def analyze_campaign(*, capture, fit_bundle, campaign, out_dir, mark, alpha, effect_floor, pairing_unit="group", aa_arm=0,
                     reprobe_ridge_alpha=None, reprobe_shuffle_groups=None,
                     token_sample_size=None, token_seed=0, activation_atol=None, activation_rtol=None,
                     manifold_covariance_ridge=None,
                     readout_captures=(), readout_ridge_alpha=None,
                     readout_training_campaigns=(),
                     wall_time_s=300, input_quota_bytes=DEFAULT_INPUT_QUOTA_BYTES, output_quota_bytes=DEFAULT_OUTPUT_QUOTA_BYTES):
    """Publish analysis.json only after complete numerical and byte validation.

    At least one random arm is required; two enable its A/A comparison. Fewer
    than ten inference units still produce effects, with unavailable bounds.
    The output directory must be new. Failed runs leave no analysis.json.
    Interchange requires explicit activation tolerances and captured heldout
    source windows. Inference groups include all base/source connections, and
    observed readout doses remain uncalibrated. Erasure-only probes and edited
    training refits are unavailable for interchange.
    Supplying reprobe_ridge_alpha enables fixed-ridge pooled re-probes at dose
    one; an explicit complete group derangement optionally supplies a null.
    Explicit activation tolerances enable retained-tap verification. Token
    diagnostics additionally require token_sample_size and the ridge probe;
    manifold_covariance_ridge enables distances and paired in-domain effects.
    Additional readout_captures with readout_ridge_alpha enable frozen probes
    on other retained read taps using matched natural training captures.
    Optional readout_training_campaigns must cover every training row exactly
    once, enabling separate refits on observed edited training activations.
    """
    try:
        return _analyze(capture=capture, fit_bundle=fit_bundle, campaign=campaign, out_dir=out_dir, mark=mark,
                        alpha=alpha, effect_floor=effect_floor, pairing_unit=pairing_unit, aa_arm=aa_arm,
                        reprobe_ridge_alpha=reprobe_ridge_alpha, reprobe_shuffle_groups=reprobe_shuffle_groups,
                        token_sample_size=token_sample_size, token_seed=token_seed,
                        activation_atol=activation_atol, activation_rtol=activation_rtol,
                        manifold_covariance_ridge=manifold_covariance_ridge,
                        readout_captures=readout_captures, readout_ridge_alpha=readout_ridge_alpha,
                        readout_training_campaigns=readout_training_campaigns,
                        wall_time_s=wall_time_s, input_quota_bytes=input_quota_bytes, output_quota_bytes=output_quota_bytes)
    except AnalysisError:
        raise
    except (ClientError, ExperimentError, EffectError, FitError, ActivationError, ManifoldError,
            TokenReprobeError, ReadoutError, RetentionError) as error:
        raise AnalysisError(str(error)) from None
    except (OSError, TypeError, ValueError, KeyError, AttributeError, OverflowError, MemoryError, FloatingPointError):
        raise AnalysisError("local analysis input or output operation failed") from None


class _ArgumentParser(argparse.ArgumentParser):
    def error(self, message):
        raise AnalysisError("invalid effect analysis arguments; use --help")


def main(argv=None):
    parser = _ArgumentParser(description=__doc__)
    for flag in ("capture", "fit-bundle", "campaign", "out-dir", "mark"):
        parser.add_argument("--" + flag, required=True)
    parser.add_argument("--alpha", type=float, required=True)
    parser.add_argument("--effect-floor", type=float, required=True)
    parser.add_argument("--pairing-unit", choices=("group", "clip"), default="group")
    parser.add_argument("--aa-arm", type=int, default=0)
    parser.add_argument("--reprobe-ridge-alpha", type=float)
    parser.add_argument("--reprobe-shuffle-groups", type=_document)
    parser.add_argument("--token-sample-size", type=int)
    parser.add_argument("--token-seed", type=int, default=0)
    parser.add_argument("--activation-atol", type=float)
    parser.add_argument("--activation-rtol", type=float)
    parser.add_argument("--manifold-covariance-ridge", type=float)
    parser.add_argument("--readout-capture", action="append", dest="readout_captures", default=[])
    parser.add_argument("--readout-ridge-alpha", type=float)
    parser.add_argument("--readout-training-campaign", action="append", dest="readout_training_campaigns", default=[])
    parser.add_argument("--wall-time-s", type=float, default=300)
    parser.add_argument("--input-quota-bytes", type=int, default=DEFAULT_INPUT_QUOTA_BYTES)
    parser.add_argument("--output-quota-bytes", type=int, default=DEFAULT_OUTPUT_QUOTA_BYTES)
    try:
        report = analyze_campaign(**vars(parser.parse_args(argv)))
    except AnalysisError as error:
        print(json.dumps({"schema": ANALYSIS_SCHEMA, "status": "refused", "message": str(error)}), file=sys.stderr)
        return 2
    print(json.dumps({"schema": ANALYSIS_SCHEMA, "status": "ok", "report": "analysis.json", "cases": len(report["cases"]), "heads": list(report["heads"])}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

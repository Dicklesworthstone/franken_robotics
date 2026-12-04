#!/usr/bin/env python3
"""Analyze held-out LEACE effects from authenticated capture/fit/campaign files.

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
import sys
import time

import numpy as np

try:
    from .nexar_wm_client import ClientError, _npy_metadata, _open_regular, _snapshot, hash_bytes
    from .nexar_wm_effects import EffectError, compare_effects, normalized_head_effects, train_head_variance
    from .nexar_wm_factors import MAX_ARRAY_BYTES
    from .nexar_wm_fit import FitError, _manifest as _fit_manifest
    from .nexar_wm_fitted import FittedBundle, _document, _group
    from .nexar_wm_interventions import (
        CAMPAIGN_SCHEMA, MARK_SCHEMA, MAX_CAMPAIGN_ARRAYS, MAX_CASES,
        ExperimentError, _DIGEST, _FILE, _authorization, _edit_digest,
        _lineage, _mark_set, _validate_description,
    )
except ImportError:
    from nexar_wm_client import ClientError, _npy_metadata, _open_regular, _snapshot, hash_bytes
    from nexar_wm_effects import EffectError, compare_effects, normalized_head_effects, train_head_variance
    from nexar_wm_factors import MAX_ARRAY_BYTES
    from nexar_wm_fit import FitError, _manifest as _fit_manifest
    from nexar_wm_fitted import FittedBundle, _document, _group
    from nexar_wm_interventions import (
        CAMPAIGN_SCHEMA, MARK_SCHEMA, MAX_CAMPAIGN_ARRAYS, MAX_CASES,
        ExperimentError, _DIGEST, _FILE, _authorization, _edit_digest,
        _lineage, _mark_set, _validate_description,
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
        if doc.get("schema") != schema or doc.get("authorization") != _authorization():
            raise AnalysisError("invalid analysis input schema or authorization")
        if any(value is not False for value in doc["authorization"].values()):
            raise AnalysisError("analysis inputs cannot grant authorization")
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
        return _join_marks(*(snapshot[0] for _path, snapshot in self.lineage_snapshots.values()))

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


def _bind(captured, fitted, campaign, alpha):
    capture, fit, run = captured.document, fitted.document, campaign.document
    if fitted.method != "leace":
        raise AnalysisError("effect analysis currently requires a LEACE fitted campaign")
    if not fitted.controls:
        raise AnalysisError("effect analysis requires fitted random controls")
    if run.get("fit_bundle") != fitted.provenance():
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
    if config.get("tap") != fitted.tap or capture.get("tap_selection") != fitted.selection or config.get("selection") != fitted.selection:
        raise AnalysisError("capture, fit and campaign tap selection mismatch")
    if alpha not in config.get("alphas", []):
        raise AnalysisError("selected alpha was not run in the campaign")
    settings = capture.get("settings", {})
    if any(settings.get(key) != config.get(key) for key in ("seed", "device")):
        raise AnalysisError("capture and campaign seed or device mismatch")
    if config.get("initialization") != {"mode": "pretrained"}:
        raise AnalysisError("campaign initialization is not pretrained")
    capture_ids, campaign_ids = capture.get("identities", {}), run.get("identities", {})
    for key in ("worker_script_blake3", "checkpoint_config_blake3"):
        if capture_ids.get(key) != campaign_ids.get(key) or (key in capture_ids) != (key in campaign_ids):
            raise AnalysisError("capture and campaign worker or checkpoint configuration identity mismatch")
    if not isinstance(capture_ids.get("worker_script_blake3"), str) or not _DIGEST.fullmatch(capture_ids["worker_script_blake3"]):
        raise AnalysisError("capture worker identity is missing")
    _, heads, selection = _validate_description(run.get("description", {}), fitted.tap, [fitted.tap])
    _, capture_heads, capture_selection = _validate_description({"description": capture.get("description")}, fitted.tap, [fitted.tap], require_write=False)
    if heads != capture_heads or selection != capture_selection or selection != fitted.selection:
        raise AnalysisError("capture and campaign head contracts or tap selection mismatch")
    return heads


def _cases(captured, campaign, fitted, *, require_unique_capture_row=False):
    rows = captured.document.get("rows")
    if not isinstance(rows, list) or not 1 <= len(rows) <= 256 or len(rows) != len(fitted.split["row_groups"]):
        raise AnalysisError("capture rows disagree with the fitted split")
    heldout, train_digests, digest_groups = {}, set(), {}
    for index, row in enumerate(rows):
        if not isinstance(row, dict) or type(row.get("row")) is not int or row["row"] != index or row.get("group_id") != fitted.split["row_groups"][index]:
            raise AnalysisError("capture row identity differs from the fitted split")
        if row.get("initialization") != {"mode": "pretrained"}:
            raise AnalysisError("capture row initialization is not pretrained")
        frame = captured.reference(row.get("frames"))
        group, digest = row["group_id"], frame["blake3"]
        digest_groups.setdefault(digest, set()).add(group)
        if index in fitted.split["train_rows"]:
            train_digests.add(digest)
        else:
            heldout.setdefault((group, digest), []).append(index)
    cases = campaign.document.get("cases")
    if not isinstance(cases, list) or not 1 <= len(cases) <= MAX_CASES:
        raise AnalysisError("invalid analysis campaign case count")
    selected, names = [], set()
    for case in cases:
        if not isinstance(case, dict):
            raise AnalysisError("invalid campaign case")
        name, group = _group(case.get("name")), _group(case.get("group_id"))
        if name.casefold() in names:
            raise AnalysisError("duplicate campaign case name")
        names.add(name.casefold())
        if case.get("source") is not None or "source_group_id" in case:
            raise AnalysisError("LEACE analysis cannot use interchange sources")
        frame = campaign.reference(case.get("inputs", {}).get("frames"))
        digest = frame["blake3"]
        matches = heldout.get((group, digest), [])
        if digest in train_digests:
            raise AnalysisError("campaign frame bytes also occur in captured training rows")
        if not matches:
            raise AnalysisError("campaign frame and group are absent from captured heldout rows")
        if require_unique_capture_row and len(matches) != 1:
            raise AnalysisError("pooled re-probe has ambiguous captured heldout rows for the same frame and group")
        if len(digest_groups[digest]) != 1:
            raise AnalysisError("identical captured frame bytes have different declared groups")
        campaign.read(frame)
        index = matches[0]
        captured.read(rows[index]["frames"])
        selected.append({"name": name, "group_id": group, "capture_row": index})
    return rows, cases, selected


def _factor_inputs(campaign, inputs, expected, fitted):
    if not isinstance(inputs, dict):
        raise AnalysisError("campaign factor inputs are missing")
    for role, descriptor in expected.items():
        staged = campaign.reference(inputs.get(role))
        actual = campaign.array(staged)
        original = fitted.array(fitted.root / descriptor["name"])
        if actual.dtype != original.dtype or actual.shape != original.shape or not np.array_equal(actual, original):
            raise AnalysisError("campaign factor differs from the authenticated fitted factor")


def _observation(arm, alpha, campaign, fitted, factor_inputs):
    observations = arm.get("observations")
    if not isinstance(observations, list) or not 1 <= len(observations) <= 64:
        raise AnalysisError("invalid campaign observation count")
    matches = [row for row in observations if isinstance(row, dict) and type(row.get("alpha")) in (int, float) and row["alpha"] == alpha]
    if len(matches) != 1:
        raise AnalysisError("selected dose is missing or duplicated in an arm")
    observation = matches[0]
    response = observation.get("response", {})
    receipt = response.get("edit", {})
    selection = {key: receipt[key] for key in ("output_path", "invocation") if key in receipt}
    expected = _edit_digest({"tap": fitted.tap, "alpha": alpha, "edit": factor_inputs}, fitted.selection)
    if receipt.get("blake3") != expected or receipt.get("tap") != fitted.tap or receipt.get("alpha") != alpha or selection != fitted.selection:
        raise AnalysisError("campaign edit receipt differs from the selected fitted intervention")
    return observation


def _head(bundle, entry, name, declaration):
    if not isinstance(entry, dict) or entry.get("kind") != declaration["kind"] or entry.get("shape") != declaration["output_shape"]:
        raise AnalysisError("prediction head contract mismatch: " + name)
    array = bundle.array(entry.get("output"))
    if list(array.shape) != declaration["output_shape"] or not array.size:
        raise AnalysisError("prediction head array has an empty or inconsistent shape")
    return array


def _response_head(bundle, response, name, declaration):
    if not isinstance(response, dict) or response.get("initialization") != {"mode": "pretrained"}:
        raise AnalysisError("prediction initialization is not pretrained")
    entry = response.get("heads", {}).get(name)
    outputs = response.get("outputs")
    if not isinstance(entry, dict) or not isinstance(outputs, list) or entry.get("output") not in outputs:
        raise AnalysisError("prediction head is absent from its response inventory")
    return _head(bundle, entry, name, declaration)


def _controls(campaign, controls, baseline, name, declaration, config):
    if not isinstance(controls, dict) or set(controls) != {"zero_edit", "self_anchor"}:
        raise AnalysisError("matched intervention controls are missing")
    zero, anchor = controls["zero_edit"], controls["self_anchor"]
    if zero.get("bit_identical") is not True or anchor.get("allclose") is not True:
        raise AnalysisError("matched intervention controls did not pass")
    actual = _response_head(campaign, zero.get("response"), name, declaration)
    if actual.dtype != baseline.dtype or actual.tobytes() != baseline.tobytes():
        raise AnalysisError("zero-edit prediction differs from baseline")
    actual = _response_head(campaign, anchor.get("response"), name, declaration)
    atol, rtol = anchor.get("atol"), anchor.get("rtol")
    if any(type(value) not in (int, float) or not math.isfinite(value) or not 0 <= value <= 1 for value in (atol, rtol)):
        raise AnalysisError("invalid self-anchor tolerances")
    if atol != config.get("self_anchor_atol") or rtol != config.get("self_anchor_rtol") or actual.dtype != baseline.dtype or not np.allclose(actual, baseline, atol=atol, rtol=rtol):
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


def _analyze(*, capture, fit_bundle, campaign, out_dir, mark, alpha, effect_floor, pairing_unit, aa_arm,
             reprobe_ridge_alpha, reprobe_shuffle_groups, wall_time_s, input_quota_bytes, output_quota_bytes):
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
    budget = _Budget(wall_time_s, input_quota_bytes)
    out_dir = Path(out_dir)
    with ExitStack() as stack:
        captured = _Bundle(capture, CAPTURE_SCHEMA, budget, stack, mark)
        run = _Bundle(campaign, CAMPAIGN_SCHEMA, budget, stack, mark)
        fitted = FittedBundle(fit_bundle, mark=mark, deadline=budget.deadline, byte_quota=max(1, input_quota_bytes - budget.used))
        budget.charge(fitted.report_identity["bytes"] + sum(item["bytes"] for item in fitted.inventory.values()))
        heads = _bind(captured, fitted, run, alpha)
        rows, cases, selected = _cases(captured, run, fitted, require_unique_capture_row=reprobe_ridge_alpha is not None)
        if aa_arm >= len(fitted.controls):
            raise AnalysisError("random A/A arm is outside the fitted control inventory")
        # Bind factor data and dose receipts once before any scientific summary.
        observations = []
        for case in cases:
            budget.checkpoint()
            _factor_inputs(run, case["inputs"], {**fitted.primary, "anchor": fitted.anchor}, fitted)
            primary = _observation(case, alpha, run, fitted, case["inputs"])
            arms = case.get("control_arms")
            if not isinstance(arms, list) or len(arms) != len(fitted.controls):
                raise AnalysisError("campaign random-control inventory differs from the fit")
            controls = []
            for arm, expected in zip(arms, fitted.controls, strict=True):
                if arm.get("name") != expected["name"] or arm.get("kind") != "random":
                    raise AnalysisError("campaign random-control names or order differ from the fit")
                factors = {role: fitted.inventory[expected[role].name] for role in ("u", "v")}
                _factor_inputs(run, arm.get("inputs"), factors, fitted)
                controls.append(_observation(arm, alpha, run, fitted, {**arm["inputs"], "anchor": case["inputs"]["anchor"]}))
            observations.append((primary, controls))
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
                train[index] = _head(captured, rows[row].get("heads", {}).get(name), name, declaration)
            normalization = train_head_variance(train)
            normalization["mean"] = normalization["mean"].tolist()
            del train
            primary_effects, random_effects = [], []
            for case, picked, (primary, control_observations) in zip(cases, selected, observations, strict=True):
                budget.checkpoint()
                baseline = _response_head(run, case.get("baseline"), name, declaration)
                captured_baseline = _head(captured, rows[picked["capture_row"]].get("heads", {}).get(name), name, declaration)
                if baseline.dtype != captured_baseline.dtype or not np.array_equal(baseline, captured_baseline):
                    raise AnalysisError("campaign baseline differs from the captured heldout prediction")
                del captured_baseline
                arms = [case, *case["control_arms"]]
                effects = []
                for arm, observation in zip(arms, [primary, *control_observations], strict=True):
                    _controls(run, arm.get("controls"), baseline, name, declaration, config)
                    edited = _response_head(run, observation.get("response"), name, declaration)
                    # Scalar summaries in report.json are deliberately not the
                    # source of measurements: derive each effect from bytes.
                    effect = normalized_head_effects(baseline[None, ...], edited[None, ...], variance=normalization["variance"])
                    effects.append(float(effect[0]))
                primary_effects.append(effects[0])
                random_effects.append(effects[1:])
            results[name] = {
                "normalization": normalization,
                "comparison": compare_effects(primary_effects, random_effects, effect_floor=effect_floor,
                                              group_ids=[case["group_id"] for case in selected],
                                              pairing_unit=pairing_unit, aa_arm=aa_arm),
            }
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
                    checkpoint=budget.checkpoint,
                )
            except ReprobeError as error:
                raise AnalysisError(str(error)) from None
            pooled_reprobe["heldout_capture_rows"] = heldout_rows
            pooled_reprobe["edited_checkpoint_taps_verified"] = False
            budget.checkpoint()
        paths = {**captured.lineage_paths("capture"), **run.lineage_paths("campaign"), **fitted.lineage_paths}
        captured.recheck_lineage()
        run.recheck_lineage()
        sidecar_mark, sources = _lineage(mark, paths)
        derived_mark = fitted.join_mark(_join_marks(sidecar_mark, captured.observed_mark(), run.observed_mark(),
                                                    captured.internal_mark, run.internal_mark, *run.artifact_marks))
        report = {
            "schema": ANALYSIS_SCHEMA, "method": "leace", "tap": fitted.tap, "tap_selection": fitted.selection,
            "inputs": {"capture": captured.identity, "fit_bundle": fitted.report_identity, "campaign": run.identity},
            "authenticated_artifacts": {"capture": captured.consumed, "fit_bundle": fitted.inventory, "campaign": run.consumed},
            "settings": {"alpha": float(alpha), "effect_floor": float(effect_floor), "pairing_unit": pairing_unit,
                         "aa_arm": aa_arm, "aa_arm_name": fitted.controls[aa_arm]["name"],
                         "reprobe_ridge_alpha": reprobe_ridge_alpha, "reprobe_shuffle_groups": reprobe_shuffle_groups,
                         "wall_time_s": float(wall_time_s), "input_quota_bytes": input_quota_bytes,
                         "output_quota_bytes": output_quota_bytes, "analysis_choices_preregistered": False},
            "split": fitted.split, "cases": selected, "heads": results, "pooled_reprobe": pooled_reprobe,
            "checks": {"capture_fit_campaign_bound": True, "heldout_frame_membership_checked": True,
                       "training_frame_overlap_absent": True, "heldout_baseline_predictions_match": True,
                       "fitted_factor_values_checked": True, "head_controls_rechecked": True,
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
                "Token erasure re-probes, nuisance separation, lawful interchange, off-manifold and self-repair checks remain required for causal-use verdicts.",
            ],
            "scope": "held-out LEACE effect observations and conditional paired bounds; no causal-use verdict",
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
        # Check bounded metadata again after the potentially longer array scan.
        captured.recheck_report()
        run.recheck_report()
        captured.recheck_lineage()
        run.recheck_lineage()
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
                     wall_time_s=300, input_quota_bytes=DEFAULT_INPUT_QUOTA_BYTES, output_quota_bytes=DEFAULT_OUTPUT_QUOTA_BYTES):
    """Publish analysis.json only after complete numerical and byte validation.

    At least one random arm is required; two enable its A/A comparison. Fewer
    than ten inference units still produce effects, with unavailable bounds.
    The output directory must be new. Failed runs leave no analysis.json.
    Supplying reprobe_ridge_alpha enables fixed-ridge pooled re-probes at dose
    one; an explicit complete group derangement optionally supplies a null.
    """
    try:
        return _analyze(capture=capture, fit_bundle=fit_bundle, campaign=campaign, out_dir=out_dir, mark=mark,
                        alpha=alpha, effect_floor=effect_floor, pairing_unit=pairing_unit, aa_arm=aa_arm,
                        reprobe_ridge_alpha=reprobe_ridge_alpha, reprobe_shuffle_groups=reprobe_shuffle_groups,
                        wall_time_s=wall_time_s, input_quota_bytes=input_quota_bytes, output_quota_bytes=output_quota_bytes)
    except AnalysisError:
        raise
    except (ClientError, ExperimentError, EffectError, FitError) as error:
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

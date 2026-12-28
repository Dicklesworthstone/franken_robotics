#!/usr/bin/env python3
"""Measure actual checkpoint outputs under paired activation interventions.

This is an offline client for a caller-selected, already admitted checkpoint,
at the same trust boundary as invoking the Python worker directly. It neither
performs ``wm.load`` admission nor grants promotion, export, or execution
authorization. It reports observations, not a scientific causal verdict.
"""

import argparse
from copy import deepcopy
from fractions import Fraction
from functools import lru_cache
import json
import math
import os
from pathlib import Path
import re
import stat
import struct
import sys
import time
import tomllib

try:
    from .nexar_wm_client import ClientError, WorkerClient, hash_bytes, hash_file
    from .nexar_wm_worker import WorkerError, _badas3_window
except ImportError:
    from nexar_wm_client import ClientError, WorkerClient, hash_bytes, hash_file
    from nexar_wm_worker import WorkerError, _badas3_window


SCHEMA = "frob.wm.intervention-observations/1"
CONTROLS_SCHEMA = "frob.wm.intervention-controls/1"
CASES_SCHEMA = "frob.wm.intervention-cases/1"
CAMPAIGN_SCHEMA = "frob.wm.intervention-campaign/1"
MARK_SCHEMA = "frob.wm.mark/1"
MAX_CONTROL_ARMS = 64
MAX_CASES = 64
MAX_CAMPAIGN_FORWARDS = 4096
MAX_CAMPAIGN_MEASUREMENTS = 65536
MAX_CAMPAIGN_ARRAYS = 262144
MAX_CACHED_LINEAGE_PAYLOAD_BYTES = 128 * 1024
MAX_CACHED_LINEAGE_DIGESTS = 64
DEFAULT_METADATA_QUOTA_BYTES = 128 * 1024 * 1024
MAX_METADATA_QUOTA_BYTES = 512 * 1024 * 1024
MAX_ARRAY_BYTES = 256 * 1024 * 1024
DEFAULT_OUTPUT_QUOTA_BYTES = 512 * 1024 * 1024
DEFAULT_TOTAL_OUTPUT_QUOTA_BYTES = 2 * 1024 * 1024 * 1024
MAX_OUTPUT_QUOTA_BYTES = 16 * 1024 * 1024 * 1024
DEFAULT_ALPHAS = (0.0, 0.25, 0.5, 0.75, 1.0)
HEAD_KINDS = {"speed", "ego-path", "collision-risk", "trajectories", "action", "other"}
_ATOM = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.:-]{0,255}\Z")
_DIGEST = re.compile(r"[0-9a-f]{64}\Z")
_FILE = re.compile(r"[A-Za-z0-9_.-]{1,128}\Z")


class ExperimentError(ValueError):
    """The experiment cannot produce a valid observation report."""


def _authorization():
    return {
        "execution_authorized": False,
        "hardware_safety_signoff": False,
        "sim_to_real_certified": False,
    }


def _finite(value, label, *, minimum=0.0, maximum=None):
    if type(value) not in (int, float):
        raise ExperimentError(label + " must be a finite number")
    try:
        value = float(value)
    except OverflowError:
        raise ExperimentError(label + " must be a finite number") from None
    if not math.isfinite(value) or value < minimum or (maximum is not None and value > maximum):
        raise ExperimentError(label + " is outside its finite bounds")
    return value


def _alphas(values):
    if not isinstance(values, (list, tuple)) or not 1 <= len(values) <= 17:
        raise ExperimentError("provide between one and seventeen alpha values")
    result = [_finite(value, "alpha", maximum=1.0) for value in values]
    if len(set(result)) != len(result):
        raise ExperimentError("alpha values must be unique")
    return result


def _tap_name(value):
    if not isinstance(value, str) or not value or len(value) > 128:
        raise ExperimentError("invalid tap name")
    leaf = value.replace("/", "_")
    if ".." in leaf or leaf.startswith(".") or leaf.endswith(".") or not _FILE.fullmatch(leaf):
        raise ExperimentError("invalid tap name")
    # Prefixes and the .npy suffix also have to fit the worker's filename cap.
    if len("self_anchor." + leaf + ".npy") > 128:
        raise ExperimentError("tap name exceeds the output filename bound")
    return value


def _json_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ExperimentError("duplicate key in lineage metadata")
        result[key] = value
    return result


def _bad_constant(_value):
    raise ExperimentError("non-finite lineage metadata")


def _metadata_bytes(path):
    """Read one bounded regular metadata file without following a symlink."""
    try:
        fd = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0))
        with os.fdopen(fd, "rb") as handle:
            info = os.fstat(handle.fileno())
            if not stat.S_ISREG(info.st_mode) or info.st_size > 1024 * 1024:
                raise ExperimentError("lineage metadata must be a bounded regular file")
            payload = handle.read(1024 * 1024 + 1)
        if len(payload) > 1024 * 1024:
            raise ExperimentError("lineage metadata exceeds its byte bound")
        return payload
    except OSError:
        raise ExperimentError("lineage metadata is unavailable") from None


@lru_cache(maxsize=MAX_CACHED_LINEAGE_DIGESTS)
def _cached_lineage_digest(payload):
    return hash_bytes(payload)


def _lineage_digest(payload):
    """Reuse a digest only for identical immutable bytes, never a file identity.

    Campaign artifacts often share their full lineage sidecar. Caching these
    small payloads avoids repeatedly compressing the same bytes while retaining
    at most 8 MiB of payloads. Every caller still reads and validates its current
    metadata; a file mutation necessarily produces a different cache key.
    """
    if type(payload) is not bytes:
        raise ExperimentError("lineage digest requires immutable bytes")
    if len(payload) > MAX_CACHED_LINEAGE_PAYLOAD_BYTES:
        return hash_bytes(payload)
    return _cached_lineage_digest(payload)


def _mark_set(value):
    if not isinstance(value, list) or len(value) > 256:
        raise ExperimentError("invalid lineage set")
    if any(not isinstance(item, str) or not _ATOM.fullmatch(item) for item in value):
        raise ExperimentError("invalid lineage set member")
    if len(value) != len(set(value)):
        raise ExperimentError("duplicate lineage set member")
    return set(value)


def _lineage(scope, paths, model_dir=None):
    if scope in ("public", "synthetic"):
        namespaces = set()
    elif isinstance(scope, str) and scope.startswith("private:") and _ATOM.fullmatch(scope[8:]):
        namespaces = {scope[8:]}
    else:
        raise ExperimentError("mark must be public, synthetic, or private:<scope>")
    licences, sources, seen = set(), [], set()

    def read_mark(path, role):
        key = str(path.absolute())
        if key in seen or not os.path.lexists(path):
            return
        seen.add(key)
        payload = _metadata_bytes(path)
        try:
            value = json.loads(
                payload, object_pairs_hook=_json_object, parse_constant=_bad_constant,
            )
        except (UnicodeError, json.JSONDecodeError, RecursionError):
            raise ExperimentError("invalid lineage JSON") from None
        if (
            not isinstance(value, dict)
            or value.get("schema") != MARK_SCHEMA
            or set(value) - {"schema", "private_namespaces", "licences", "parents"}
        ):
            raise ExperimentError("invalid lineage sidecar")
        namespaces.update(_mark_set(value.get("private_namespaces")))
        licences.update(_mark_set(value.get("licences")))
        parents = value.get("parents", [])
        if (
            not isinstance(parents, list) or len(parents) > 1024
            or any(not isinstance(item, str) or not _DIGEST.fullmatch(item) for item in parents)
        ):
            raise ExperimentError("invalid lineage parents")
        sources.append({"role": role, "blake3": _lineage_digest(payload)})

    for role, path in paths.items():
        path = Path(path)
        for sidecar in (Path(str(path) + ".mark.json"), path.with_suffix(".mark.json")):
            read_mark(sidecar, role)
    if model_dir is not None:
        read_mark(model_dir / "model.mark.json", "checkpoint")
    license_path = model_dir / "model_license.toml" if model_dir is not None else None
    if license_path is not None and os.path.lexists(license_path):
        payload = _metadata_bytes(license_path)
        try:
            license_doc = tomllib.loads(payload.decode("utf-8"))
        except (UnicodeError, tomllib.TOMLDecodeError):
            raise ExperimentError("invalid checkpoint licence metadata") from None
        license_id = license_doc.get("license_id")
        if not isinstance(license_id, str) or not _ATOM.fullmatch(license_id):
            raise ExperimentError("checkpoint licence identifier is missing or invalid")
        licences.add(license_id)
        sources.append({"role": "checkpoint_licence", "blake3": _lineage_digest(payload)})
    if len(namespaces) > 256 or len(licences) > 256:
        raise ExperimentError("joined lineage exceeds its set bounds")
    return {
        "schema": MARK_SCHEMA,
        "private_namespaces": sorted(namespaces),
        "licences": sorted(licences),
    }, sources


def _input_descriptor(value):
    return {"name": value["name"], "blake3": value["blake3"]}


def _control_specs(control_arms):
    """Snapshot declared controls; labels do not certify rank or provenance."""
    manifest = None
    if isinstance(control_arms, (str, os.PathLike)):
        path = Path(control_arms)
        payload = _metadata_bytes(path)
        try:
            document = json.loads(payload, object_pairs_hook=_json_object, parse_constant=_bad_constant)
        except (UnicodeError, json.JSONDecodeError, RecursionError):
            raise ExperimentError("invalid control-arm manifest JSON") from None
        if not isinstance(document, dict) or set(document) != {"schema", "arms"} or document["schema"] != CONTROLS_SCHEMA:
            raise ExperimentError("invalid control-arm manifest")
        control_arms = document["arms"]
        if not isinstance(control_arms, list) or not control_arms:
            raise ExperimentError("control-arm manifest requires at least one arm")
        manifest = {"path": path, "blake3": hash_bytes(payload)}
    if not isinstance(control_arms, (tuple, list)) or len(control_arms) > MAX_CONTROL_ARMS:
        raise ExperimentError("at most sixty-four control arms are supported")
    result, names = [], {"primary"}
    for arm in control_arms:
        if not isinstance(arm, dict) or set(arm) != {"name", "kind", "u", "v"}:
            raise ExperimentError("each control arm requires exactly name, kind, u and v")
        name, kind = arm["name"], arm["kind"]
        if (
            not isinstance(name, str) or not _FILE.fullmatch(name) or ".." in name or name == "."
            or len(name) > 64 or name.casefold() in names
            or not isinstance(kind, str) or kind not in ("random", "nuisance")
        ):
            raise ExperimentError("invalid or duplicate control-arm name or kind")
        names.add(name.casefold())
        resolved = {"name": name, "kind": kind}
        for role in ("u", "v"):
            value = arm[role]
            if not isinstance(value, (str, os.PathLike)) or not os.fspath(value):
                raise ExperimentError("control factors require local file paths")
            try:
                factor_path = Path(value)
            except TypeError:
                raise ExperimentError("control factors require local file paths") from None
            if manifest is not None and not factor_path.is_absolute():
                factor_path = manifest["path"].parent / factor_path
            resolved[role] = factor_path
        result.append(resolved)
    return result, manifest


def _case_specs(cases):
    """Snapshot named cases; group identifiers do not certify a held-out split."""
    manifest = None
    if isinstance(cases, (str, os.PathLike)):
        path = Path(cases)
        payload = _metadata_bytes(path)
        try:
            document = json.loads(payload, object_pairs_hook=_json_object, parse_constant=_bad_constant)
        except (UnicodeError, json.JSONDecodeError, RecursionError):
            raise ExperimentError("invalid case manifest JSON") from None
        if not isinstance(document, dict) or set(document) != {"schema", "cases"} or document["schema"] != CASES_SCHEMA:
            raise ExperimentError("invalid case manifest")
        cases = document["cases"]
        manifest = {"path": path, "blake3": hash_bytes(payload)}
    if not isinstance(cases, (tuple, list)) or not 1 <= len(cases) <= MAX_CASES:
        raise ExperimentError("a campaign requires between one and sixty-four cases")
    result, names = [], set()
    for case in cases:
        required = {"name", "group_id", "frames_npy"}
        if not isinstance(case, dict) or set(case) not in (
            required | {"source_frames_npy"}, required | {"anchor"},
        ):
            raise ExperimentError("each case requires name, group_id, frames_npy and exactly one source or anchor")
        name, group = case["name"], case["group_id"]
        if (
            not isinstance(name, str) or not _FILE.fullmatch(name) or ".." in name or name == "." or len(name) > 64
            or name.casefold() in names or not isinstance(group, str) or not _FILE.fullmatch(group)
            or ".." in group or group == "."
        ):
            raise ExperimentError("invalid or duplicate case name or group identifier")
        names.add(name.casefold())
        resolved = {"name": name, "group_id": group}
        for key in set(case) - {"name", "group_id"}:
            value = case[key]
            if not isinstance(value, (str, os.PathLike)) or not os.fspath(value):
                raise ExperimentError("case arrays require local file paths")
            try:
                array_path = Path(value)
            except TypeError:
                raise ExperimentError("case arrays require local file paths") from None
            if manifest is not None and not array_path.is_absolute():
                array_path = manifest["path"].parent / array_path
            resolved[key] = array_path
        result.append(resolved)
    return result, manifest


def _campaign_forward_count(case_specs, arm_count, doses):
    source_count = sum("source_frames_npy" in case for case in case_specs)
    forwards = len(case_specs) * (1 + arm_count * (2 + len(doses))) + source_count
    if forwards > MAX_CAMPAIGN_FORWARDS:
        raise ExperimentError("campaign exceeds the forward-job planning limit")
    return forwards


def _campaign_plan(case_specs, arm_count, doses, heads, taps):
    case_count = len(case_specs)
    forwards = _campaign_forward_count(case_specs, arm_count, doses)
    measurements = case_count * arm_count * len(doses) * len(heads)
    arrays = forwards * (len(heads) + len(taps))
    if measurements > MAX_CAMPAIGN_MEASUREMENTS:
        raise ExperimentError("campaign exceeds the measurement-row planning limit")
    if arrays > MAX_CAMPAIGN_ARRAYS:
        raise ExperimentError("campaign exceeds the output-array planning limit")
    longest_job = "p00c00_self" if arm_count > 1 else "p00_self"
    if any(len(longest_job + ".head." + name + ".npy") > 128 for name in heads):
        raise ExperimentError("campaign head filename exceeds the worker name bound")
    if any(len(longest_job + "." + name.replace("/", "_") + ".npy") > 128 for name in taps):
        raise ExperimentError("campaign tap filename exceeds the worker name bound")
    return {"forward_jobs": forwards, "measurement_rows": measurements, "output_arrays": arrays}


def _identities(model_dir):
    identities = {
        "worker_script_blake3": hash_file(Path(__file__).with_name("nexar_wm_worker.py")),
        "checkpoint_reference": str(model_dir), "checkpoint_reference_verified": False,
    }
    config_path = model_dir / "config.json"
    if os.path.lexists(config_path):
        identities["checkpoint_config_blake3"] = hash_bytes(_metadata_bytes(config_path))
    return identities


def _edit_digest(edit, selection):
    """Reproduce frob.wm.edit/1 and optional edit-binding/1 identities."""
    identity = {
        "schema": "frob.wm.edit/1", "tap": edit["tap"],
        "alpha_f64_le": struct.pack("<d", float(edit["alpha"])).hex(),
        **{role: edit["edit"][role]["blake3"] for role in ("u", "v", "anchor")},
    }
    digest = hash_bytes(json.dumps(identity, sort_keys=True, separators=(",", ":")).encode("utf-8"))
    if selection:
        binding = {"schema": "frob.wm.edit-binding/1", "base_edit_blake3": digest, **selection}
        digest = hash_bytes(json.dumps(binding, sort_keys=True, separators=(",", ":")).encode("utf-8"))
    return digest


def _npy_size(array, np):
    class CountBytes:
        def __init__(self):
            self.size = 0

        def write(self, data):
            self.size += len(data)
            return len(data)

    counter = CountBytes()
    np.save(counter, array, allow_pickle=False)
    return counter.size


def _validate_description(response, tap, read_taps, *, require_write=True):
    description = response.get("description")
    if not isinstance(description, dict):
        raise ExperimentError("worker description is missing")
    capabilities = description.get("taps")
    if not isinstance(capabilities, dict):
        raise ExperimentError("worker tap capabilities are missing")
    read, write = capabilities.get("read"), capabilities.get("write")
    if not isinstance(read, list) or tap not in read:
        raise ExperimentError("the selected tap must be declared readable")
    if require_write and (not isinstance(write, list) or tap not in write):
        raise ExperimentError("the intervention tap must be declared readable and writable")
    if any(name not in read for name in read_taps):
        raise ExperimentError("a requested read tap is not declared")
    heads = description.get("heads")
    if not isinstance(heads, list) or not 1 <= len(heads) <= 256:
        raise ExperimentError("at least one declared prediction head is required")
    declared = {}
    for head in heads:
        if not isinstance(head, dict):
            raise ExperimentError("invalid prediction head declaration")
        name, kind, shape = head.get("name"), head.get("kind"), head.get("output_shape")
        if (
            not isinstance(name, str) or not _FILE.fullmatch(name) or ".." in name
            or name in declared or not isinstance(kind, str) or kind not in HEAD_KINDS
            or not isinstance(shape, list) or len(shape) > 6
            or any(type(size) is not int or not 0 <= size <= 2**31 for size in shape)
        ):
            raise ExperimentError("invalid prediction head declaration")
        if math.prod(shape) > MAX_ARRAY_BYTES // 8:
            raise ExperimentError("prediction head exceeds its array bound")
        declared[name] = head
    selection = {}
    for field, label in (("outputs", "output_path"), ("invocations", "invocation")):
        values = capabilities.get(field, {})
        if not isinstance(values, dict):
            raise ExperimentError("invalid tap selector metadata")
        if tap in values:
            selected = values[tap]
            if label == "output_path":
                if not isinstance(selected, list) or len(selected) > 16 or any(
                    not ((type(item) is int and 0 <= item <= 2**31)
                         or (isinstance(item, str) and len(item) <= 128)) for item in selected
                ):
                    raise ExperimentError("invalid tap output selector")
                selected = list(selected)
            elif type(selected) is not int or not 0 <= selected <= 2**31:
                raise ExperimentError("invalid tap invocation selector")
            selection[label] = selected
    return description, declared, selection


def _validate_frames(array, description, np):
    contract = description.get("input", {})
    if not isinstance(contract, dict):
        raise ExperimentError("invalid declared input contract")
    if description.get("model_type") == "badas3":
        if contract.get("dtype") != "<f4" or type(contract.get("rank")) is not int or contract["rank"] != 5:
            raise ExperimentError("invalid BADAS3 input contract")
        try:
            _badas3_window(array, contract.get("num_frames"), contract.get("height"), contract.get("width"))
        except WorkerError as error:
            raise ExperimentError(str(error)) from None
        return
    if not contract:
        return
    dtype, rank = contract.get("dtype"), contract.get("rank")
    if dtype not in ("<f4", "<f8") or type(rank) is not int or not 0 <= rank <= 6:
        raise ExperimentError("invalid declared input contract")
    if array.ndim != rank:
        raise ExperimentError("prepared input rank differs from the checkpoint declaration")
    if "shape" in contract:
        shape = contract["shape"]
        if (
            not isinstance(shape, list) or len(shape) != rank
            or any(type(size) is not int or not 0 <= size <= 2**31 for size in shape)
            or tuple(shape) != array.shape
        ):
            raise ExperimentError("prepared input shape differs from the checkpoint declaration")
    if array.size > MAX_ARRAY_BYTES // np.dtype(dtype).itemsize:
        raise ExperimentError("converted input exceeds its array bound")
    try:
        with np.errstate(over="raise", invalid="raise"):
            converted = array.astype(dtype)
    except (FloatingPointError, OverflowError):
        raise ExperimentError("input cannot be represented in the declared dtype") from None
    if not np.isfinite(converted).all():
        raise ExperimentError("input cannot be represented in the declared dtype")


def _response_arrays(read_array, response, heads, read_taps, np):
    """Bind semantic names to authenticated files and reject shape drift."""
    inventory = {item["name"]: item for item in response["outputs"]}
    observed_heads = response.get("heads")
    if not isinstance(observed_heads, dict) or set(observed_heads) != set(heads):
        raise ExperimentError("response heads differ from the checkpoint declaration")
    arrays, descriptors = {}, {}
    for name, declaration in heads.items():
        observed = observed_heads[name]
        if (
            not isinstance(observed, dict) or observed.get("kind") != declaration["kind"]
            or observed.get("shape") != declaration["output_shape"]
        ):
            raise ExperimentError("prediction head metadata changed during inference")
        descriptor = observed.get("output")
        if not isinstance(descriptor, dict) or inventory.get(descriptor.get("name")) != descriptor:
            raise ExperimentError("prediction head is absent from the authenticated output inventory")
        array = read_array(descriptor)
        if array.shape != tuple(declaration["output_shape"]):
            raise ExperimentError("prediction head shape changed during inference")
        arrays[("head", name)], descriptors[("head", name)] = array, descriptor
    for name in read_taps:
        filename = response["job_id"] + "." + name.replace("/", "_") + ".npy"
        descriptor = inventory.get(filename)
        if descriptor is None:
            raise ExperimentError("read tap is absent from the authenticated output inventory")
        arrays[("tap", name)], descriptors[("tap", name)] = read_array(descriptor), descriptor
    if len({descriptor["name"] for descriptor in descriptors.values()}) != len(descriptors):
        raise ExperimentError("prediction heads and taps share an output file")
    if set(inventory) != {descriptor["name"] for descriptor in descriptors.values()}:
        raise ExperimentError("inference returned an unexpected output array")
    if any(not np.isfinite(array).all() for array in arrays.values()):
        raise ExperimentError("inference returned non-finite values")
    return arrays, descriptors


def _within_baseline_tolerance(actual, baseline, atol, rtol, np):
    """Compare in binary64 with the baseline as the relative reference."""
    if actual.shape != baseline.shape or actual.dtype != baseline.dtype:
        return False
    # NumPy can round a Python tolerance to the prediction's float32 dtype.
    # Bound the temporary arrays even for a full activation tensor.
    chunks = np.nditer(
        (actual, baseline), flags=["external_loop", "buffered", "zerosize_ok"],
        op_dtypes=[np.float64, np.float64], buffersize=65536,
    )
    with np.errstate(over="ignore", under="ignore", invalid="ignore"):
        for observed, reference in chunks:
            if not (np.isfinite(observed).all() and np.isfinite(reference).all()):
                return False
            difference = np.abs(observed - reference)
            limit = atol + rtol * np.abs(reference)
            # The subtraction and the two tolerance operations each round.
            # Allow for those roundings, including subnormals, before deciding
            # on a float comparison. Only the boundary needs exact arithmetic.
            gap = difference - limit
            error = 4 * (math.ulp(1.) * np.maximum(difference, limit) + math.ulp(0.))
            if np.any(gap > error):
                return False
            # Standalone tolerances can overflow even for two finite inputs.
            # In particular, inf <= inf is not proof of agreement.
            uncertain = (observed != reference) & ((np.abs(gap) <= error) | ~np.isfinite(gap))
            if uncertain.any():
                absolute, relative = Fraction(atol), Fraction(rtol)
                for index in np.flatnonzero(uncertain):
                    before = Fraction(float(reference[index]))
                    after = Fraction(float(observed[index]))
                    if abs(after - before) > absolute + relative * abs(before):
                        return False
    return True


def _compare_control(baseline, observed, np, *, exact, atol, rtol):
    if baseline.keys() != observed.keys():
        raise ExperimentError("control outputs differ from baseline outputs")
    for name, expected in baseline.items():
        actual = observed[name]
        if expected.shape != actual.shape or expected.dtype != actual.dtype:
            raise ExperimentError("control output shape or dtype differs from baseline")
        if exact:
            agrees = expected.tobytes(order="C") == actual.tobytes(order="C")
        else:
            agrees = _within_baseline_tolerance(actual, expected, atol, rtol, np)
        if not agrees:
            kind = "zero-edit" if exact else "self-anchor"
            raise ExperimentError(kind + " control changed the forward pass")


def _head_changes(baseline, edited, baseline_descriptors, edited_descriptors, heads, np):
    result = {}
    for name, declaration in heads.items():
        key = ("head", name)
        before, after = baseline[key], edited[key]
        if before.shape != after.shape:
            raise ExperimentError("prediction shape changed during the dose sweep")
        try:
            with np.errstate(over="raise", invalid="raise", under="ignore"):
                delta = np.subtract(after, before, dtype=np.float64).reshape(-1)
                max_abs = float(np.max(np.abs(delta))) if delta.size else 0.0
                # As in normalized_head_effects, square in power-of-two units.
                # The total can be representable even when each square rounds to zero.
                exponent = math.frexp(max_abs)[1]
                np.ldexp(delta, -exponent, out=delta)
                np.square(delta, out=delta)
                squared_l2 = math.ldexp(float(np.sum(delta)), 2 * exponent)
        except (FloatingPointError, OverflowError):
            raise ExperimentError("head-change summary exceeds finite numeric bounds") from None
        if not math.isfinite(max_abs) or not math.isfinite(squared_l2):
            raise ExperimentError("head-change summary exceeds finite numeric bounds")
        result[name] = {
            "kind": declaration["kind"], "shape": list(before.shape),
            "max_abs": max_abs, "squared_l2": squared_l2,
            "baseline": baseline_descriptors[key], "edited": edited_descriptors[key],
        }
    return result


def _measurement_rows(result):
    rows = []
    primary = {"name": "primary", "kind": "primary", "observations": result["observations"]}
    for arm in [primary, *result.get("control_arms", [])]:
        for observation in arm["observations"]:
            for head, change in observation["heads"].items():
                row = {
                    "arm": arm["name"], "kind": arm["kind"], "alpha": observation["alpha"], "head": head,
                    **{key: change[key] for key in ("max_abs", "squared_l2", "baseline", "edited")},
                    "edit_blake3": observation["response"]["edit"]["blake3"],
                }
                if "name" in result:
                    row = {"case": result["name"], "group_id": result["group_id"], **row}
                rows.append(row)
    return rows


def _run_session(
    *, model_dir, u, v, tap, out_dir, mark, frames_npy=None,
    source_frames_npy=None, anchor=None, alphas=DEFAULT_ALPHAS, read_taps=(), seed=42,
    device="cpu", timeout_s=60, output_quota_bytes=DEFAULT_OUTPUT_QUOTA_BYTES,
    self_anchor_atol=1e-8, self_anchor_rtol=1e-6,
    total_output_quota_bytes=DEFAULT_TOTAL_OUTPUT_QUOTA_BYTES, wall_time_s=600,
    control_arms=(), cases=None, campaign=False, metadata_quota_bytes=None, fit_bundle=None,
    split_role="heldout",
):
    """Run controls and an actual-model dose sweep, then write report.json.

    Inputs are already prepared NPY tensors. U and V use the raw tap coordinates;
    this function performs no probe fitting or standardization. ``mark`` is the
    caller's dataset scope; adjacent mark sidecars can only add restrictions.
    Optional controls are a list of declared random/nuisance arms or a manifest
    path. Their factor shapes match the primary arm; mathematical rank,
    randomness and nuisance provenance are not certified by that shape check.
    The output directory must not exist. Failures leave no successful report.
    """
    started = time.monotonic()
    wall_time_s = _finite(wall_time_s, "whole-session wall time", maximum=3600.0)
    if wall_time_s == 0:
        raise ExperimentError("whole-session wall time must be positive")
    deadline = started + wall_time_s
    doses = _alphas(alphas)
    if not isinstance(split_role, str) or split_role not in ("heldout", "train"):
        raise ExperimentError("fitted campaign split_role must be heldout or train")
    if split_role != "heldout" and (fit_bundle is None or not campaign):
        raise ExperimentError("training split_role requires a fitted campaign")
    fitted = None
    if fit_bundle is not None:
        if not campaign or any(value is not None for value in (u, v, tap)) or control_arms != ():
            raise ExperimentError("fitted campaigns forbid manually supplied factors, tap or controls")
        try:
            from .nexar_wm_fitted import FittedBundle
        except ImportError:
            from nexar_wm_fitted import FittedBundle
        fitted = FittedBundle(fit_bundle, mark=mark, deadline=deadline, byte_quota=total_output_quota_bytes)
        u, v = (fitted.root / fitted.primary[role]["name"] for role in ("u", "v"))
        tap, control_arms = fitted.tap, fitted.controls
    tap = _tap_name(tap)
    if not isinstance(read_taps, (tuple, list)) or len(read_taps) > 255:
        raise ExperimentError("invalid read tap list")
    taps = [tap]
    for name in read_taps:
        name = _tap_name(name)
        if name not in taps:
            taps.append(name)
    leaves = [name.replace("/", "_").casefold() for name in taps]
    if len(leaves) != len(set(leaves)):
        raise ExperimentError("read tap filenames collide")
    if not campaign and (source_frames_npy is None) == (anchor is None):
        raise ExperimentError("provide exactly one source window or explicit anchor")
    if type(seed) is not int or not 0 <= seed <= 2**64 - 1:
        raise ExperimentError("seed must be an unsigned 64-bit integer")
    timeout_s = _finite(timeout_s, "timeout")
    if timeout_s == 0:
        raise ExperimentError("timeout must be positive")
    if type(output_quota_bytes) is not int or not 1 <= output_quota_bytes <= MAX_OUTPUT_QUOTA_BYTES:
        raise ExperimentError("invalid output quota")
    if type(total_output_quota_bytes) is not int or not 1 <= total_output_quota_bytes <= MAX_OUTPUT_QUOTA_BYTES:
        raise ExperimentError("invalid total output quota")
    if campaign:
        if metadata_quota_bytes is None:
            metadata_quota_bytes = DEFAULT_METADATA_QUOTA_BYTES
        if type(metadata_quota_bytes) is not int or not 1 <= metadata_quota_bytes <= MAX_METADATA_QUOTA_BYTES:
            raise ExperimentError("invalid campaign metadata quota")
    elif metadata_quota_bytes is not None:
        raise ExperimentError("metadata quota is available only for campaigns")
    tolerance_limit = 1.0 if campaign else None
    atol = _finite(self_anchor_atol, "self-anchor absolute tolerance", maximum=tolerance_limit)
    rtol = _finite(self_anchor_rtol, "self-anchor relative tolerance", maximum=tolerance_limit)
    if device not in ("cpu", "mps", "cuda"):
        raise ExperimentError("unsupported device")
    model_dir, out_dir = Path(model_dir), Path(out_dir)

    def checkpoint(client=None):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise ExperimentError("whole-session wall-time budget exhausted")
        if client is not None:
            client.timeout_s = min(timeout_s, remaining)
        return remaining

    checkpoint()
    control_specs, control_manifest = _control_specs(control_arms)
    if fitted is not None:
        control_manifest = fitted.control_manifest
    if campaign:
        case_specs, case_manifest = fitted.cases(cases, split_role=split_role) if fitted is not None else _case_specs(cases)
        _campaign_forward_count(case_specs, 1 + len(control_specs), doses)
        paths = {"u": u, "v": v}
    else:
        case_manifest = None
        single_case = {"frames_npy": frames_npy}
        single_case["source_frames_npy" if source_frames_npy is not None else "anchor"] = (
            source_frames_npy if source_frames_npy is not None else anchor
        )
        case_specs = [single_case]
        paths = {"frames": frames_npy, "u": u, "v": v}
    case_roles = []
    for index, case in enumerate(case_specs):
        roles = {}
        for role, key in (("frames", "frames_npy"), ("source_frames", "source_frames_npy"), ("anchor", "anchor")):
            if key in case:
                staged_role = f"p{index:02d}_{role}" if campaign else role
                roles[role] = staged_role
                paths[staged_role] = case[key]
        case_roles.append(roles)
    for index, arm in enumerate(control_specs):
        for role in ("u", "v"):
            paths[f"c{index:02d}_{role}"] = arm[role]
    lineage_paths = dict(paths)
    if control_manifest is not None:
        lineage_paths["control_manifest"] = control_manifest["path"]
    if case_manifest is not None:
        lineage_paths["case_manifest"] = case_manifest["path"]
    if fitted is not None:
        lineage_paths.update(fitted.lineage_paths)
    derived_mark, mark_sources = _lineage(mark, lineage_paths, model_dir)
    if fitted is not None:
        derived_mark = fitted.join_mark(derived_mark)
    import numpy as np

    identities = _identities(model_dir)
    checkpoint()
    if sum(Path(path).stat().st_size for path in paths.values()) > total_output_quota_bytes:
        raise ExperimentError("staged inputs exceed the total output quota")
    try:
        out_dir.mkdir(mode=0o700, parents=True, exist_ok=False)
    except OSError:
        raise ExperimentError("output directory must be new and writable") from None

    artifacts, parents, accounted, requests = {}, [], {}, []
    retained_bytes = 0
    metadata_bytes = 0

    def charge_metadata(size):
        nonlocal metadata_bytes
        if campaign and metadata_bytes + size > metadata_quota_bytes:
            raise ExperimentError("campaign metadata quota exhausted")
        metadata_bytes += size

    def write_sidecar(path):
        checkpoint()
        payload = (json.dumps({**derived_mark, "parents": list(parents)}, sort_keys=True, allow_nan=False) + "\n").encode("utf-8")
        charge_metadata(len(payload))
        with path.open("xb") as handle:
            handle.write(payload)
        checkpoint()

    def remaining_bytes():
        return total_output_quota_bytes - retained_bytes

    def account(descriptor):
        nonlocal retained_bytes
        name = descriptor["name"]
        identity = {**_input_descriptor(descriptor), "bytes": (out_dir / name).stat().st_size}
        if name in accounted:
            if accounted[name] != identity:
                raise ExperimentError("artifact identity changed during the experiment")
            return identity
        if identity["bytes"] > remaining_bytes():
            raise ExperimentError("retained arrays exceed the total output quota")
        retained_bytes += identity["bytes"]
        accounted[name] = identity
        return identity

    def record(descriptor):
        name = descriptor["name"]
        item = {**account(descriptor), "mark": derived_mark}
        if name in artifacts:
            if artifacts[name] != item:
                raise ExperimentError("artifact identity changed during the experiment")
            return
        artifacts[name] = item
        write_sidecar(out_dir / (name + ".mark.json"))

    def record_response(response):
        for descriptor in response["outputs"]:
            record(descriptor)

    with WorkerClient(
        model_dir=model_dir, scratch_dir=out_dir, device=device,
        timeout_s=min(timeout_s, checkpoint()),
    ) as client:
        def stage_file(name, path):
            checkpoint(client)
            if Path(path).stat().st_size > remaining_bytes():
                raise ExperimentError("staged input exceeds the remaining total output quota")
            checkpoint(client)
            # Fitted factors are decoded from the authenticated immutable bytes;
            # the original source path is never reopened for consumption.
            descriptor = (
                client.stage_array(name, fitted.array(path))
                if fitted is not None and fitted.contains_array(path)
                else client.stage_file(name, path)
            )
            account(descriptor)
            checkpoint(client)
            return descriptor

        def stage_array(name, array):
            checkpoint(client)
            if array.nbytes > remaining_bytes() or _npy_size(array, np) > remaining_bytes():
                raise ExperimentError("generated array exceeds the remaining total output quota")
            checkpoint(client)
            descriptor = client.stage_array(name, array)
            record(descriptor)
            checkpoint(client)
            return descriptor

        def read_array(descriptor):
            checkpoint(client)
            array = client.read_array(descriptor)
            checkpoint(client)
            return array

        def request(job, job_id, **kwargs):
            checkpoint(client)
            quota = min(output_quota_bytes, remaining_bytes())
            if job in ("infer", "infer-edit") and quota == 0:
                raise ExperimentError("total output quota exhausted before inference")
            if control_specs or campaign:
                requests.append(deepcopy({
                    "job": job, "job_id": job_id, "inputs": kwargs.get("inputs", []),
                    "params": kwargs.get("params", {}), "output_quota_bytes": quota,
                }))
            response = client.request(job, job_id, output_quota_bytes=quota, **kwargs)
            record_response(response)
            checkpoint(client)
            return response

        staged_inputs = {role: stage_file(role + ".npy", path) for role, path in paths.items()}
        common_inputs = {role: staged_inputs[role] for role in ("u", "v")}
        case_inputs = [{
            "frames": staged_inputs[roles["frames"]], **common_inputs,
            **{role: staged_inputs[staged_role] for role, staged_role in roles.items() if role != "frames"},
        } for roles in case_roles]
        matched_factors = [{
            "name": arm["name"], "kind": arm["kind"],
            "inputs": {role: staged_inputs[f"c{index:02d}_{role}"] for role in ("u", "v")},
        } for index, arm in enumerate(control_specs)]
        parents.extend(sorted(
            {item["blake3"] for item in staged_inputs.values()}
            | {item["blake3"] for item in mark_sources}
            | {value for key, value in identities.items() if key.endswith("_blake3")}
            | ({control_manifest["blake3"]} if control_manifest is not None else set())
            | ({case_manifest["blake3"]} if case_manifest is not None else set())
            | ({fitted.report_identity["blake3"]} if fitted is not None else set())
        ))
        if len(parents) > 1024:
            raise ExperimentError("artifact lineage exceeds the parent-digest bound")
        for descriptor in staged_inputs.values():
            record(descriptor)
        factors = {role: read_array(common_inputs[role]) for role in ("u", "v")}
        if (
            factors["u"].ndim != 2 or factors["v"].ndim != 2
            or factors["u"].shape != factors["v"].shape
            or any(size == 0 for size in factors["u"].shape)
        ):
            raise ExperimentError("U and V must have the same nonempty matrix shape")
        if any(array.size > MAX_ARRAY_BYTES // 8 for array in factors.values()):
            raise ExperimentError("edit factors exceed their f64 array bound")
        for arm in matched_factors:
            for role in ("u", "v"):
                control_factor = read_array(arm["inputs"][role])
                if control_factor.shape != factors["u"].shape:
                    raise ExperimentError("all control factors must match the primary factor shape")
                del control_factor
        factor_shape = factors["u"].shape
        width = factor_shape[0]
        del factors
        for inputs in case_inputs:
            if "anchor" in inputs:
                anchor_array = read_array(inputs["anchor"])
                if not 1 <= anchor_array.ndim <= 6 or not anchor_array.size or anchor_array.shape[-1] != width:
                    raise ExperimentError("explicit anchor is incompatible with the edit factors")
                del anchor_array

        if fitted is not None:
            fitted.recheck()
        described = request("describe", "describe")
        description, heads, selection = _validate_description(described, tap, taps)
        if fitted is not None:
            fitted.check_selection(selection)
        plan = _campaign_plan(case_specs, 1 + len(matched_factors), doses, heads, taps) if campaign else None
        if campaign:
            sidecar_size = len((json.dumps({**derived_mark, "parents": list(parents)}, sort_keys=True, allow_nan=False) + "\n").encode("utf-8"))
            # Remaining sidecars: every planned output, the shared zero factor,
            # and the final report's mark. Report bytes are charged when streamed.
            if metadata_bytes + (plan["output_arrays"] + 2) * sidecar_size > metadata_quota_bytes:
                raise ExperimentError("planned campaign sidecars exceed the metadata quota")
        for inputs in case_inputs:
            for role in ("frames", "source_frames"):
                if role in inputs:
                    _validate_frames(read_array(inputs[role]), description, np)
        params = {"seed": str(seed), "tap_layers": taps, "init": "pretrained", "init_seed": "0"}

        def infer(job_id, inputs, *, frame_role="frames", edit=None):
            request_params = dict(params)
            if edit is not None:
                request_params.update(edit)
            response = request(
                "infer-edit" if edit is not None else "infer", job_id,
                inputs=[inputs[frame_role]], params=client.inference_params(request_params),
            )
            if response.get("initialization") != {"mode": "pretrained"}:
                raise ExperimentError("inference initialization differs from the requested checkpoint mode")
            if edit is not None:
                receipt = response.get("edit")
                receipt_selection = {
                    key: receipt[key] for key in ("output_path", "invocation") if isinstance(receipt, dict) and key in receipt
                }
                if (
                    not isinstance(receipt, dict) or receipt.get("tap") != tap
                    or type(receipt.get("alpha")) not in (int, float) or receipt["alpha"] != edit["alpha"]
                    or not isinstance(receipt.get("blake3"), str) or not _DIGEST.fullmatch(receipt["blake3"])
                    or json.dumps(receipt_selection, sort_keys=True) != json.dumps(selection, sort_keys=True)
                    or receipt["blake3"] != _edit_digest(edit, selection)
                ):
                    raise ExperimentError("intervention receipt differs from the requested edit or selected tap")
            arrays, descriptors = _response_arrays(read_array, response, heads, taps, np)
            return response, arrays, descriptors

        zero = None

        def run_case(inputs, prefix):
            # Arrays, including source/baseline aliases, stay inside this scope;
            # only responses, descriptors and scalar measurements are retained.
            nonlocal zero
            baseline, base_arrays, base_descriptors = infer(prefix + "_base" if prefix else "baseline", inputs)
            base_tap = base_arrays[("tap", tap)]
            if not 1 <= base_tap.ndim <= 6 or not base_tap.size or base_tap.shape[-1] != width:
                raise ExperimentError("captured tap is incompatible with the edit factors")
            source = None
            if "source_frames" in inputs:
                source, source_arrays, source_descriptors = infer(
                    prefix + "_src" if prefix else "source", inputs, frame_role="source_frames",
                )
                anchor_array = source_arrays[("tap", tap)]
                inputs["anchor"] = _input_descriptor(source_descriptors[("tap", tap)])
                del source_arrays
            else:
                anchor_array = read_array(inputs["anchor"])
            if anchor_array.shape not in ((width,), base_tap.shape):
                raise ExperimentError("anchor must match the tap shape or be one feature-width vector")
            if zero is None:
                zero = stage_array("zero_u.npy", np.zeros(factor_shape, dtype=np.float64))
            edit_arrays = {role: inputs[role] for role in ("u", "v", "anchor")}
            matched_arms = deepcopy(matched_factors)

            def edit_job(job_id, alpha, arm_edit):
                return infer(job_id, inputs, edit={"tap": tap, "alpha": alpha, "edit": arm_edit})

            def run_controls(arm_edit, zero_job, self_job):
                zero_response, zero_arrays, zero_descriptors = edit_job(zero_job, 1.0, {**arm_edit, "u": zero})
                _compare_control(base_arrays, zero_arrays, np, exact=True, atol=0.0, rtol=0.0)
                if any(base_descriptors[key]["blake3"] != value["blake3"] for key, value in zero_descriptors.items()):
                    raise ExperimentError("zero-edit control changed serialized output bytes")
                del zero_arrays
                self_response, self_arrays, _ = edit_job(self_job, 1.0, {
                    **arm_edit, "anchor": _input_descriptor(base_descriptors[("tap", tap)]),
                })
                _compare_control(base_arrays, self_arrays, np, exact=False, atol=atol, rtol=rtol)
                return {
                    "zero_edit": {"bit_identical": True, "response": zero_response},
                    "self_anchor": {"allclose": True, "atol": atol, "rtol": rtol, "response": self_response},
                }

            def run_sweep(arm_edit, job_prefix):
                observations = []
                for index, alpha in enumerate(doses):
                    response, arrays, descriptors = edit_job(f"{job_prefix}{index:02d}", alpha, arm_edit)
                    for name in taps:
                        if arrays[("tap", name)].shape != base_arrays[("tap", name)].shape:
                            raise ExperimentError("read tap shape changed during the dose sweep")
                    observations.append({
                        "alpha": alpha, "response": response,
                        "heads": _head_changes(base_arrays, arrays, base_descriptors, descriptors, heads, np),
                    })
                    del arrays
                return observations

            primary_controls = run_controls(
                edit_arrays, prefix + "_zero" if prefix else "zero_edit", prefix + "_self" if prefix else "self_anchor",
            )
            for index, arm in enumerate(matched_arms):
                arm_edit = {**arm["inputs"], "anchor": inputs["anchor"]}
                arm["controls"] = run_controls(arm_edit, f"{prefix}c{index:02d}_zero", f"{prefix}c{index:02d}_self")
            # Every arm in this case passes both checks before any dose in it.
            observations = run_sweep(edit_arrays, prefix + "_d" if prefix else "dose_")
            for index, arm in enumerate(matched_arms):
                dose_prefix = f"{prefix}c{index:02d}d" if prefix else f"c{index:02d}_d"
                arm["observations"] = run_sweep({**arm["inputs"], "anchor": inputs["anchor"]}, dose_prefix)
            result = {
                "inputs": inputs, "baseline": baseline, "source": source,
                "controls": primary_controls, "observations": observations,
            }
            if matched_arms:
                result["control_arms"] = matched_arms
            return result

        case_results = []
        for index, inputs in enumerate(case_inputs):
            result = run_case(inputs, f"p{index:02d}" if campaign else "")
            if campaign:
                result = {"name": case_specs[index]["name"], "group_id": case_specs[index]["group_id"], **result}
                if fitted is not None and result["name"] in fitted.case_sources:
                    result["source_group_id"] = fitted.case_sources[result["name"]]
            case_results.append(result)
        shutdown = request("shutdown", "shutdown")

    checkpoint()
    final_identities = _identities(model_dir)
    final_mark, final_mark_sources = _lineage(mark, lineage_paths, model_dir)
    if fitted is not None:
        final_mark = fitted.join_mark(final_mark)
        fitted.recheck()
    if control_manifest is not None:
        if hash_bytes(_metadata_bytes(control_manifest["path"])) != control_manifest["blake3"]:
            raise ExperimentError("control-arm manifest changed during the experiment")
    if case_manifest is not None:
        if hash_bytes(_metadata_bytes(case_manifest["path"])) != case_manifest["blake3"]:
            raise ExperimentError("case manifest changed during the experiment")
    checkpoint()
    if final_identities != identities:
        raise ExperimentError("worker or checkpoint configuration identity changed during the experiment")
    if final_mark != derived_mark or final_mark_sources != mark_sources:
        raise ExperimentError("privacy or licence lineage changed during the experiment")

    report = {
        "schema": CAMPAIGN_SCHEMA if campaign else SCHEMA, "declared_dataset_scope": mark, "mark": derived_mark,
        "mark_sources": mark_sources, "authorization": _authorization(),
        "identities": identities, "description": described,
        "configuration": {
            "tap": tap, "read_taps": taps, "selection": selection, "alphas": doses,
            "seed": str(seed), "initialization": {"mode": "pretrained"}, "device": device,
            "self_anchor_atol": atol, "self_anchor_rtol": rtol,
            "output_quota_bytes": output_quota_bytes, "timeout_s": timeout_s,
            "total_output_quota_bytes": total_output_quota_bytes, "wall_time_s": wall_time_s,
        },
        "shutdown": shutdown,
        "artifacts": list(artifacts.values()),
        "usage": {"retained_array_bytes": retained_bytes},
    }
    if campaign:
        report["cases"] = case_results
        report["configuration"]["planning"] = plan
        report["configuration"]["metadata_quota_bytes"] = metadata_quota_bytes
        report["measurements"] = [row for result in case_results for row in _measurement_rows(result)]
        report["requests"] = requests
        if fitted is not None:
            report["configuration"]["split_role"] = split_role
            report["fit_bundle"] = fitted.provenance(split_role=split_role)
    else:
        report.update(case_results[0])
        if control_specs:
            report["requests"] = requests
            report["measurements"] = _measurement_rows(case_results[0])
    for field, manifest, schema in (
        ("control_manifest", control_manifest, CONTROLS_SCHEMA), ("case_manifest", case_manifest, CASES_SCHEMA),
    ):
        if manifest is not None:
            report["configuration"][field] = {"schema": schema, "blake3": manifest["blake3"]}
    checkpoint()
    write_sidecar(out_dir / "report.json.mark.json")
    if campaign:
        report["usage"]["metadata_bytes_before_report"] = metadata_bytes
    pending = out_dir / "report.pending.json"
    with pending.open("xb") as handle:
        encoder = json.JSONEncoder(sort_keys=True, indent=2, allow_nan=False)
        for chunk in encoder.iterencode(report):
            checkpoint()
            payload = chunk.encode("utf-8")
            charge_metadata(len(payload))
            handle.write(payload)
        charge_metadata(1)
        handle.write(b"\n")
    checkpoint()
    if fitted is not None:
        fitted.recheck()
    # Publish a complete report without replacing a concurrently created path.
    os.link(pending, out_dir / "report.json")
    try:
        pending.unlink()
    except OSError:
        pass  # The complete report has already been published successfully.
    return report


def run_experiment(
    *, model_dir, frames_npy, u, v, tap, out_dir, mark,
    source_frames_npy=None, anchor=None, alphas=DEFAULT_ALPHAS, read_taps=(), seed=42,
    device="cpu", timeout_s=60, output_quota_bytes=DEFAULT_OUTPUT_QUOTA_BYTES,
    self_anchor_atol=1e-8, self_anchor_rtol=1e-6,
    total_output_quota_bytes=DEFAULT_TOTAL_OUTPUT_QUOTA_BYTES, wall_time_s=600,
    control_arms=(),
):
    """Run one paired experiment, preserving the original schema and filenames."""
    return _run_session(
        model_dir=model_dir, frames_npy=frames_npy, u=u, v=v, tap=tap, out_dir=out_dir, mark=mark,
        source_frames_npy=source_frames_npy, anchor=anchor, alphas=alphas, read_taps=read_taps, seed=seed,
        device=device, timeout_s=timeout_s, output_quota_bytes=output_quota_bytes,
        self_anchor_atol=self_anchor_atol, self_anchor_rtol=self_anchor_rtol,
        total_output_quota_bytes=total_output_quota_bytes, wall_time_s=wall_time_s, control_arms=control_arms,
    )


def run_campaign(
    *, cases, model_dir, u, v, tap, out_dir, mark,
    alphas=DEFAULT_ALPHAS, read_taps=(), seed=42, device="cpu", timeout_s=60,
    output_quota_bytes=DEFAULT_OUTPUT_QUOTA_BYTES, self_anchor_atol=1e-8, self_anchor_rtol=1e-6,
    total_output_quota_bytes=DEFAULT_TOTAL_OUTPUT_QUOTA_BYTES, wall_time_s=600, control_arms=(),
    metadata_quota_bytes=DEFAULT_METADATA_QUOTA_BYTES,
):
    """Measure named cases through one checkpoint, without split or use claims.

    ``cases`` is a list/tuple or a bounded case-manifest path. All cases share
    factors, seed, doses, declared heads and global budgets. Each case's arrays
    are released after its responses and scalar observations are collected.
    """
    return _run_session(
        campaign=True, cases=cases, model_dir=model_dir, u=u, v=v, tap=tap, out_dir=out_dir, mark=mark,
        alphas=alphas, read_taps=read_taps, seed=seed, device=device, timeout_s=timeout_s,
        output_quota_bytes=output_quota_bytes, self_anchor_atol=self_anchor_atol, self_anchor_rtol=self_anchor_rtol,
        total_output_quota_bytes=total_output_quota_bytes, wall_time_s=wall_time_s, control_arms=control_arms,
        metadata_quota_bytes=metadata_quota_bytes,
    )


def run_fitted_campaign(
    *, fit_bundle, cases, model_dir, out_dir, mark,
    alphas=DEFAULT_ALPHAS, read_taps=(), seed=42, device="cpu", timeout_s=60,
    output_quota_bytes=DEFAULT_OUTPUT_QUOTA_BYTES, self_anchor_atol=1e-8, self_anchor_rtol=1e-6,
    total_output_quota_bytes=DEFAULT_TOTAL_OUTPUT_QUOTA_BYTES, wall_time_s=600,
    metadata_quota_bytes=DEFAULT_METADATA_QUOTA_BYTES, split_role="heldout",
):
    """Measure cases from one declared split using authenticated fitted factors.

    LEACE uses the fitted training mean; interchange requires each case's source
    window and source_group_id. Factors, tap and controls come from the bundle.
    Group and model provenance remain unattested. ``seed`` is the forward seed,
    independent of the seed previously used to fit the random controls.
    The default ``split_role="heldout"`` preserves held-out effect evaluation.
    Explicit ``split_role="train"`` admits LEACE training groups only, producing
    training activations for diagnostic readout refits, never held-out effects.
    """
    return _run_session(
        campaign=True, fit_bundle=fit_bundle, cases=cases, model_dir=model_dir,
        u=None, v=None, tap=None, out_dir=out_dir, mark=mark,
        alphas=alphas, read_taps=read_taps, seed=seed, device=device, timeout_s=timeout_s,
        output_quota_bytes=output_quota_bytes, self_anchor_atol=self_anchor_atol, self_anchor_rtol=self_anchor_rtol,
        total_output_quota_bytes=total_output_quota_bytes, wall_time_s=wall_time_s,
        metadata_quota_bytes=metadata_quota_bytes, split_role=split_role,
    )


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("model-dir", "out-dir", "mark"):
        parser.add_argument("--" + name, required=True)
    for name in ("u", "v", "tap"):
        parser.add_argument("--" + name)
    parser.add_argument("--fit-bundle", help="Authenticated fit.json supplying factors, controls, tap and split")
    parser.add_argument("--split-role", choices=("heldout", "train"),
                        help="Fitted campaigns only: heldout (default), or train for diagnostic readout refits")
    inputs = parser.add_mutually_exclusive_group(required=True)
    inputs.add_argument("--frames-npy")
    inputs.add_argument("--cases", help="Bounded manifest of named cases and group identifiers")
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--source-frames-npy")
    source.add_argument("--anchor")
    parser.add_argument("--control-arms", default=(), help="Bounded manifest of declared random/nuisance factor pairs")
    parser.add_argument("--alphas", default="0,0.25,0.5,0.75,1")
    parser.add_argument("--read-tap", action="append", default=[], dest="read_taps")
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--device", choices=("cpu", "mps", "cuda"), default="cpu")
    parser.add_argument("--timeout-s", type=float, default=60.0)
    parser.add_argument("--output-quota-bytes", type=int, default=DEFAULT_OUTPUT_QUOTA_BYTES)
    parser.add_argument("--total-output-quota-bytes", type=int, default=DEFAULT_TOTAL_OUTPUT_QUOTA_BYTES)
    parser.add_argument("--wall-time-s", type=float, default=600.0)
    parser.add_argument("--metadata-quota-bytes", type=int, help="Campaign-only sidecar and report byte budget")
    parser.add_argument("--self-anchor-atol", type=float, default=1e-8)
    parser.add_argument("--self-anchor-rtol", type=float, default=1e-6)
    args = vars(parser.parse_args(argv))
    campaign = args["cases"] is not None
    fit_bundle = args.pop("fit_bundle")
    split_role = args.pop("split_role")
    if fit_bundle is not None:
        if not campaign or any(args[key] is not None for key in ("u", "v", "tap")) or args["control_arms"] != ():
            parser.error("--fit-bundle requires --cases and forbids --u, --v, --tap and --control-arms")
        for key in ("u", "v", "tap", "control_arms"):
            args.pop(key)
        args["split_role"] = "heldout" if split_role is None else split_role
    elif split_role is not None:
        parser.error("--split-role requires --fit-bundle")
    elif any(args[key] is None for key in ("u", "v", "tap")):
        parser.error("manual interventions require --u, --v and --tap")
    if campaign:
        if args["source_frames_npy"] is not None or args["anchor"] is not None:
            parser.error("--cases cannot be combined with --source-frames-npy or --anchor")
        for key in ("frames_npy", "source_frames_npy", "anchor"):
            args.pop(key)
    else:
        if args["source_frames_npy"] is None and args["anchor"] is None:
            parser.error("single-case mode requires --source-frames-npy or --anchor")
        if args["metadata_quota_bytes"] is not None:
            parser.error("--metadata-quota-bytes requires --cases")
        args.pop("cases")
        args.pop("metadata_quota_bytes")
    try:
        try:
            args["alphas"] = [float(value) for value in args["alphas"].split(",")]
        except ValueError:
            raise ExperimentError("alphas must be comma-separated finite numbers") from None
        if fit_bundle is not None:
            report = run_fitted_campaign(fit_bundle=fit_bundle, **args)
        else:
            report = run_campaign(**args) if campaign else run_experiment(**args)
    except (ClientError, ExperimentError, OSError, ImportError) as error:
        message = str(error) if isinstance(error, (ClientError, ExperimentError)) else "local runtime or file operation failed"
        print(json.dumps({"status": "error", "error": type(error).__name__, "message": message}), file=sys.stderr)
        return 2
    summary = {"schema": report["schema"], "status": "ok", "report": "report.json"}
    if campaign:
        summary.update(cases=len(report["cases"]), observations=sum(len(case["observations"]) for case in report["cases"]))
    else:
        summary["observations"] = len(report["observations"])
    print(json.dumps(summary))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

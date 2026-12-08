#!/usr/bin/env python3
"""Prepare authenticated, training-only factors for checkpoint interventions.

The input manifest declares row groups and a disjoint train/held-out split.
Only training rows reach the numerical fitter. Every exported tensor inherits
the privacy and licence marks of the manifest and both input arrays. This tool
does not attest group provenance or checkpoint identity, run a checkpoint, or
make a causal-use claim. Run it inside the repository's machine envelope;
atomic NumPy/LAPACK operations cannot be interrupted by its stage deadline.
"""

import argparse
import io
import json
import math
import os
from pathlib import Path
import sys
import time

import numpy as np

try:
    from .nexar_wm_client import (
        ClientError, _npy_metadata, _open_regular, _snapshot, hash_bytes,
    )
    from .nexar_wm_factors import (
        FactorError, MAX_ARRAY_BYTES, MAX_FEATURES, MAX_SAMPLES, MAX_TARGETS,
        _settings as _factor_settings, fit_intervention_factors,
    )
    from .nexar_wm_interventions import (
        CONTROLS_SCHEMA, ExperimentError, _DIGEST, _FILE, _authorization,
        _bad_constant, _json_object, _lineage, _metadata_bytes, _tap_name,
    )
except ImportError:
    from nexar_wm_client import (
        ClientError, _npy_metadata, _open_regular, _snapshot, hash_bytes,
    )
    from nexar_wm_factors import (
        FactorError, MAX_ARRAY_BYTES, MAX_FEATURES, MAX_SAMPLES, MAX_TARGETS,
        _settings as _factor_settings, fit_intervention_factors,
    )
    from nexar_wm_interventions import (
        CONTROLS_SCHEMA, ExperimentError, _DIGEST, _FILE, _authorization,
        _bad_constant, _json_object, _lineage, _metadata_bytes, _tap_name,
    )


INPUT_SCHEMA = "frob.wm.intervention-fit-inputs/1"
FIT_SCHEMA = "frob.wm.intervention-fit/1"
DEFAULT_INPUT_QUOTA_BYTES = 512 * 1024 * 1024
DEFAULT_OUTPUT_QUOTA_BYTES = 512 * 1024 * 1024
MAX_QUOTA_BYTES = 16 * 1024 * 1024 * 1024
MAX_METADATA_BYTES = 8 * 1024 * 1024


class FitError(ValueError):
    """A factor bundle cannot be prepared or safely published."""


def _quota(value, label):
    if type(value) is not int or not 0 < value <= MAX_QUOTA_BYTES:
        raise FitError(label + " must be a positive integer byte quota at most 16 GiB")
    return value


def _group(value):
    if (
        not isinstance(value, str) or not _FILE.fullmatch(value)
        or ".." in value or value == "."
    ):
        raise FitError("invalid group identifier")
    return value


def _selection(value):
    if not isinstance(value, dict) or set(value) - {"output_path", "invocation"}:
        raise FitError("invalid declared tap selection")
    if "output_path" in value:
        path = value["output_path"]
        if not isinstance(path, list) or len(path) > 16 or any(
            not ((type(item) is int and 0 <= item <= 2**31)
                 or (isinstance(item, str) and len(item) <= 128))
            for item in path
        ):
            raise FitError("invalid declared tap output path")
    if "invocation" in value:
        if type(value["invocation"]) is not int or not 0 <= value["invocation"] <= 2**31:
            raise FitError("invalid declared tap invocation")
    return value


def _manifest(payload, path):
    try:
        document = json.loads(payload, object_pairs_hook=_json_object, parse_constant=_bad_constant)
    except (UnicodeError, json.JSONDecodeError, RecursionError):
        raise FitError("invalid factor-input manifest JSON") from None
    required = {"schema", "tap", "latents", "targets", "groups", "split"}
    if (
        not isinstance(document, dict) or not required <= set(document)
        or set(document) - required - {"tap_selection", "model_weight_id"}
        or document["schema"] != INPUT_SCHEMA
    ):
        raise FitError("invalid factor-input manifest fields or schema")
    _tap_name(document["tap"])
    if "tap_selection" in document:
        _selection(document["tap_selection"])
    if "model_weight_id" in document:
        value = document["model_weight_id"]
        if not isinstance(value, str) or not _DIGEST.fullmatch(value):
            raise FitError("invalid declared model weight digest")

    # Validate the complete split before opening either array, including when
    # those array paths do not exist. Group IDs are declarations, not evidence
    # that two differently named drives are actually independent.
    groups, split = document["groups"], document["split"]
    if not isinstance(groups, list) or not 1 <= len(groups) <= MAX_SAMPLES:
        raise FitError("row groups exceed their count bounds")
    groups = [_group(value) for value in groups]
    if not isinstance(split, dict) or set(split) != {"train", "heldout"}:
        raise FitError("split requires exactly train and heldout group lists")
    for name in ("train", "heldout"):
        values = split[name]
        if not isinstance(values, list) or not values or len(values) > MAX_SAMPLES:
            raise FitError("split group lists must be nonempty and bounded")
        for value in values:
            _group(value)
        if len(set(values)) != len(values):
            raise FitError("duplicate split group identifier")
    train, heldout = set(split["train"]), set(split["heldout"])
    if train & heldout:
        raise FitError("training and heldout groups overlap")
    if train | heldout != set(groups):
        raise FitError("split has absent or unassigned groups")
    train_rows = [index for index, group in enumerate(groups) if group in train]
    heldout_rows = [index for index, group in enumerate(groups) if group in heldout]
    if len(train_rows) < 4:
        raise FitError("factor fitting requires at least four training rows")

    paths = {}
    for role in ("latents", "targets"):
        descriptor = document[role]
        if not isinstance(descriptor, dict) or set(descriptor) != {"path", "blake3"}:
            raise FitError("array descriptors require exactly path and blake3")
        local, digest = descriptor["path"], descriptor["blake3"]
        if (
            not isinstance(local, str) or not local or len(local) > 4096 or "\x00" in local
            or not isinstance(digest, str) or not _DIGEST.fullmatch(digest)
        ):
            raise FitError("invalid local array path or digest")
        local = Path(local)
        paths[role] = local if local.is_absolute() else path.parent / local
    return document, paths, {
        "train_groups": list(split["train"]), "heldout_groups": list(split["heldout"]),
        "train_rows": train_rows, "heldout_rows": heldout_rows, "row_groups": groups,
    }


def _capture(path, *, maximum, deadline):
    """Authenticate one bounded regular file; _snapshot takes FD ownership."""
    fd = _open_regular(path)
    try:
        if os.fstat(fd).st_size > min(maximum, MAX_ARRAY_BYTES):
            raise FitError("input array exceeds its remaining byte quota")
    except BaseException:
        os.close(fd)
        raise
    payload, digest = _snapshot(fd, deadline=deadline)
    if len(payload) > maximum:
        raise FitError("input array exceeds its remaining byte quota")
    return payload, digest


def _prepare(
    *, manifest, out_dir, mark, method, ridge_alpha, random_controls, seed,
    rank_rtol, input_quota_bytes, output_quota_bytes, wall_time_s,
):
    started = time.monotonic()
    _factor_settings(method, ridge_alpha, random_controls, seed, rank_rtol)
    _quota(input_quota_bytes, "input_quota_bytes")
    _quota(output_quota_bytes, "output_quota_bytes")
    if type(wall_time_s) not in (int, float):
        raise FitError("wall-time limit must be a finite positive number")
    try:
        valid_time = math.isfinite(wall_time_s) and 0 < wall_time_s <= 3600
    except OverflowError:
        valid_time = False
    if not valid_time:
        raise FitError("wall-time limit must be positive and at most one hour")
    deadline = started + float(wall_time_s)

    def checkpoint():
        if time.monotonic() >= deadline:
            raise FitError("factor preparation exceeded its wall-time limit")

    checkpoint()
    if (
        not isinstance(manifest, (str, os.PathLike)) or not os.fspath(manifest)
        or not isinstance(out_dir, (str, os.PathLike)) or not os.fspath(out_dir)
    ):
        raise FitError("manifest and output directory require local paths")
    manifest, out_dir = Path(manifest), Path(out_dir)
    if os.path.lexists(out_dir):
        raise FitError("output directory must be new")
    payload = _metadata_bytes(manifest)
    checkpoint()
    manifest_digest = hash_bytes(payload)
    document, paths, split = _manifest(payload, manifest)
    input_bytes = len(payload)
    if input_bytes > input_quota_bytes:
        raise FitError("input manifest exceeds the input byte quota")
    inputs = {"manifest": {"blake3": manifest_digest, "bytes": len(payload), "schema": INPUT_SCHEMA}}
    lineage_paths = {"manifest": manifest, **paths}
    derived_mark, lineage_sources = _lineage(mark, lineage_paths)
    checkpoint()

    row_count, train_rows = len(split["row_groups"]), split["train_rows"]
    training = {}
    width = None
    for role in ("latents", "targets"):
        checkpoint()
        payload, digest = _capture(paths[role], maximum=input_quota_bytes - input_bytes, deadline=deadline)
        if digest != document[role]["blake3"]:
            raise FitError(role + " digest differs from the input manifest")
        input_bytes += len(payload)
        dtype, shape, fortran, offset, _ = _npy_metadata(payload, deadline=deadline)
        if role == "latents":
            if len(shape) != 2 or shape[0] != row_count or not 1 <= shape[1] <= MAX_FEATURES:
                raise FitError("latent matrix shape differs from the row groups or feature bounds")
            width, columns = shape[1], shape[1]
        else:
            if (
                len(shape) not in (1, 2) or shape[0] != row_count
                or (len(shape) == 2 and not 1 <= shape[1] <= min(MAX_TARGETS, width))
            ):
                raise FitError("target array shape differs from the row groups or target bounds")
            columns = 1 if len(shape) == 1 else shape[1]
        if len(train_rows) * columns > MAX_ARRAY_BYTES // 8:
            raise FitError("converted training rows exceed the float64 byte bound")
        inputs[role] = {"blake3": digest, "bytes": len(payload), "dtype": dtype, "shape": list(shape)}
        source = np.frombuffer(payload, dtype=dtype, offset=offset).reshape(shape, order="F" if fortran else "C")
        # Advanced indexing selects the declared training rows before float64
        # conversion or any moment, rank, normalization or hyperparameter fit.
        training[role] = np.array(source[train_rows], dtype=np.float64, order="C", copy=True)
        del source, payload
        checkpoint()

    fitted = fit_intervention_factors(
        training["latents"], training["targets"], method=method, ridge_alpha=ridge_alpha,
        random_controls=random_controls, seed=seed, rank_rtol=rank_rtol,
    )
    del training
    checkpoint()

    def recheck():
        checkpoint()
        current = _metadata_bytes(manifest)
        if len(current) != inputs["manifest"]["bytes"] or hash_bytes(current) != manifest_digest:
            raise FitError("input manifest changed during factor preparation")
        checkpoint()
        for role in ("latents", "targets"):
            current, digest = _capture(paths[role], maximum=inputs[role]["bytes"], deadline=deadline)
            if len(current) != inputs[role]["bytes"] or digest != inputs[role]["blake3"]:
                raise FitError("input array changed during factor preparation")
            del current
            checkpoint()
        final_mark, final_sources = _lineage(mark, lineage_paths)
        if final_mark != derived_mark or final_sources != lineage_sources:
            raise FitError("privacy or licence lineage changed during factor preparation")
        checkpoint()

    # A changed input must not even begin an apparently successful bundle.
    recheck()
    out_dir.mkdir(mode=0o700, parents=True, exist_ok=False)
    parents = sorted(
        {item["blake3"] for item in inputs.values()}
        | {item["blake3"] for item in lineage_sources}
    )
    mark_document = {**derived_mark, "parents": parents}
    artifacts = {}
    written_bytes = 0
    metadata_bytes = 0

    def charge(size, *, metadata):
        nonlocal written_bytes, metadata_bytes
        if written_bytes + size > output_quota_bytes:
            raise FitError("factor bundle exceeds its output byte quota")
        if metadata and metadata_bytes + size > MAX_METADATA_BYTES:
            raise FitError("factor bundle exceeds its generated metadata byte quota")
        written_bytes += size
        if metadata:
            metadata_bytes += size

    def json_bytes(value):
        checkpoint()
        limit = min(output_quota_bytes - written_bytes, MAX_METADATA_BYTES - metadata_bytes)
        buffer = bytearray()
        for chunk in json.JSONEncoder(sort_keys=True, indent=2, allow_nan=False).iterencode(value):
            checkpoint()
            encoded = chunk.encode("utf-8")
            if len(buffer) + len(encoded) + 1 > limit:
                raise FitError("generated metadata exceeds the remaining byte quota")
            buffer.extend(encoded)
        buffer.append(10)
        return bytes(buffer)

    def write_bytes(name, contents, *, metadata, inventory=True):
        checkpoint()
        charge(len(contents), metadata=metadata)
        descriptor = {"name": name, "blake3": hash_bytes(contents), "bytes": len(contents)}
        checkpoint()
        with (out_dir / name).open("xb") as handle:
            if handle.write(contents) != len(contents):
                raise FitError("incomplete output file write")
        if inventory:
            artifacts[name] = descriptor
        checkpoint()
        return descriptor

    def write_mark(name):
        # Marks are counted in storage quotas, but are not recursively marked
        # or listed as tensor/manifest artifacts themselves.
        write_bytes(name + ".mark.json", json_bytes(mark_document), metadata=True, inventory=False)

    def write_array(name, array):
        checkpoint()
        with io.BytesIO() as buffer:
            np.save(buffer, np.ascontiguousarray(array, dtype="<f8"), allow_pickle=False)
            contents = buffer.getvalue()
        descriptor = write_bytes(name, contents, metadata=False)
        write_mark(name)
        return descriptor

    primary = {role: write_array(role + ".npy", fitted[role]) for role in ("u", "v")}
    anchor = write_array("anchor.npy", fitted["anchor"])
    normalization = {"mean": anchor}
    for role in ("scale", "filters", "target_mean"):
        normalization[role] = write_array(role + ".npy", fitted[role])
    arms = []
    for arm in fitted["random_controls"]:
        for role in ("u", "v"):
            write_array(arm["name"] + "_" + role + ".npy", arm[role])
        arms.append({
            "name": arm["name"], "kind": arm["kind"],
            "u": arm["name"] + "_u.npy", "v": arm["name"] + "_v.npy",
        })
    controls = None
    if arms:
        name = "control-arms.json"
        controls = write_bytes(name, json_bytes({"schema": CONTROLS_SCHEMA, "arms": arms}), metadata=True)
        write_mark(name)
    write_mark("fit.json")
    report = {
        "schema": FIT_SCHEMA, "method": method, "rank": fitted["rank"], "tap": document["tap"],
        "declared_tap_selection": document.get("tap_selection"),
        "declared_model_weight_id": document.get("model_weight_id"),
        "model_identity_attested": False, "group_provenance_attested": False,
        "settings": {
            "ridge_alpha": float(ridge_alpha), "random_controls": random_controls, "seed": str(seed),
            "rank_rtol": float(rank_rtol), "input_quota_bytes": input_quota_bytes,
            "output_quota_bytes": output_quota_bytes, "wall_time_s": float(wall_time_s),
            "generated_metadata_limit_bytes": MAX_METADATA_BYTES, "numpy_version": np.__version__,
        },
        "inputs": inputs, "split": split, "primary": primary, "anchor": anchor,
        "normalization": normalization, "control_arms": controls,
        "diagnostics": fitted["diagnostics"], "artifacts": dict(artifacts),
        "mark": derived_mark, "declared_dataset_scope": mark, "lineage_sources": lineage_sources,
        "authorization": _authorization(),
        "scope": "training-only factor preparation; no held-out effects or causal-use verdict",
    }
    # Pending report bytes and all sidecars consume the same aggregate quota.
    # Publication occurs only after a second bounded input/lineage recheck.
    pending = "fit.pending.json"
    write_bytes(pending, json_bytes(report), metadata=True, inventory=False)
    recheck()
    checkpoint()
    os.link(out_dir / pending, out_dir / "fit.json")
    try:
        (out_dir / pending).unlink()
    except OSError:
        pass  # The complete, validated report was already published.
    return report


def prepare_factors(
    *, manifest, out_dir, mark, method="leace", ridge_alpha=1e-6, random_controls=32,
    seed=42, rank_rtol=1e-10, input_quota_bytes=DEFAULT_INPUT_QUOTA_BYTES,
    output_quota_bytes=DEFAULT_OUTPUT_QUOTA_BYTES, wall_time_s=300,
):
    """Prepare a new local factor bundle from a digest-bound split manifest.

    Input bytes include the manifest and both NPY arrays. Every source read,
    including the post-fit and pre-publication rechecks, is bounded. Generated
    arrays, JSON and mark sidecars share one output quota; generated metadata
    additionally has an 8 MiB cap. No successful fit.json is published on a
    failed fit, identity check, deadline or quota.
    """
    try:
        return _prepare(
            manifest=manifest, out_dir=out_dir, mark=mark, method=method, ridge_alpha=ridge_alpha,
            random_controls=random_controls, seed=seed, rank_rtol=rank_rtol,
            input_quota_bytes=input_quota_bytes, output_quota_bytes=output_quota_bytes,
            wall_time_s=wall_time_s,
        )
    except FitError:
        raise
    except (ClientError, ExperimentError, FactorError) as error:
        raise FitError(str(error)) from None
    except (OSError, TypeError, ValueError, OverflowError, MemoryError):
        raise FitError("local factor input or output operation failed") from None


class _ArgumentParser(argparse.ArgumentParser):
    def error(self, message):
        raise FitError("invalid factor preparation arguments; use --help")


def main(argv=None):
    parser = _ArgumentParser(description=__doc__)
    for name in ("manifest", "out-dir", "mark"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--method", choices=("leace", "interchange"), default="leace")
    parser.add_argument("--ridge-alpha", type=float, default=1e-6)
    parser.add_argument("--random-controls", type=int, default=32)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--rank-rtol", type=float, default=1e-10)
    parser.add_argument("--input-quota-bytes", type=int, default=DEFAULT_INPUT_QUOTA_BYTES)
    parser.add_argument("--output-quota-bytes", type=int, default=DEFAULT_OUTPUT_QUOTA_BYTES)
    parser.add_argument("--wall-time-s", type=float, default=300)
    try:
        report = prepare_factors(**vars(parser.parse_args(argv)))
    except FitError as error:
        print(json.dumps({"schema": FIT_SCHEMA, "status": "refused", "message": str(error)}), file=sys.stderr)
        return 2
    print(json.dumps({
        "schema": FIT_SCHEMA, "status": "ok", "report": "fit.json",
        "method": report["method"], "rank": report["rank"],
    }))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

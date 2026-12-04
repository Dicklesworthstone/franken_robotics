#!/usr/bin/env python3
"""Capture declared checkpoint taps and heads into a marked fitting dataset.

Prepared tensors are passed to one persistent pretrained worker unchanged.
Each window contributes the mean of its feature-last tap over all preceding
axes. This pooled representation does not establish token-level erasure.
Group labels and any supplied model weight digest remain declarations.
Run under the repository's external machine envelope as well as this deadline.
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
    from .nexar_wm_client import ClientError, WorkerClient, _npy_metadata, hash_bytes
    from .nexar_wm_factors import MAX_ARRAY_BYTES, MAX_FEATURES, MAX_TARGETS
    from .nexar_wm_fit import (
        FitError, INPUT_SCHEMA as FIT_INPUT_SCHEMA, MAX_METADATA_BYTES,
        _capture as _snapshot_file, _manifest as _fit_manifest, _quota,
    )
    from .nexar_wm_interventions import (
        ExperimentError, _DIGEST, _FILE, _authorization, _bad_constant,
        _json_object, _lineage, _metadata_bytes, _npy_size,
        _response_arrays, _validate_description, _validate_frames,
    )
except ImportError:
    from nexar_wm_client import ClientError, WorkerClient, _npy_metadata, hash_bytes
    from nexar_wm_factors import MAX_ARRAY_BYTES, MAX_FEATURES, MAX_TARGETS
    from nexar_wm_fit import (
        FitError, INPUT_SCHEMA as FIT_INPUT_SCHEMA, MAX_METADATA_BYTES,
        _capture as _snapshot_file, _manifest as _fit_manifest, _quota,
    )
    from nexar_wm_interventions import (
        ExperimentError, _DIGEST, _FILE, _authorization, _bad_constant,
        _json_object, _lineage, _metadata_bytes, _npy_size,
        _response_arrays, _validate_description, _validate_frames,
    )


INPUT_SCHEMA = "frob.wm.capture-inputs/1"
CAPTURE_SCHEMA = "frob.wm.capture/1"
MAX_CASES = 256
DEFAULT_INPUT_QUOTA_BYTES = 512 * 1024 * 1024
DEFAULT_OUTPUT_QUOTA_BYTES = 2 * 1024 * 1024 * 1024
DEFAULT_PER_FORWARD_OUTPUT_QUOTA_BYTES = 512 * 1024 * 1024


class CaptureError(ValueError):
    """The checkpoint capture cannot safely produce a complete dataset."""


def _manifest(payload, path):
    try:
        document = json.loads(payload, object_pairs_hook=_json_object, parse_constant=_bad_constant)
    except (UnicodeError, json.JSONDecodeError, RecursionError):
        raise CaptureError("invalid capture-input manifest JSON") from None
    required = {"schema", "tap", "cases", "split"}
    if (
        not isinstance(document, dict) or not required <= set(document)
        or set(document) - required - {"tap_selection", "model_weight_id"}
        or document["schema"] != INPUT_SCHEMA
    ):
        raise CaptureError("invalid capture-input manifest fields or schema")
    cases = document["cases"]
    if not isinstance(cases, list) or not 1 <= len(cases) <= MAX_CASES:
        raise CaptureError("capture case count exceeds its bounds")
    names, paths, targets, groups = set(), [], [], []
    for case in cases:
        if not isinstance(case, dict) or set(case) != {"name", "group_id", "frames", "target"}:
            raise CaptureError("invalid capture case fields")
        name = case["name"]
        if (
            not isinstance(name, str) or not _FILE.fullmatch(name)
            or len(name) > 64 or ".." in name or name == "." or name.casefold() in names
        ):
            raise CaptureError("invalid or duplicate capture case name")
        names.add(name.casefold())
        groups.append(case["group_id"])
        target = case["target"] if isinstance(case["target"], list) else [case["target"]]
        if not 1 <= len(target) <= MAX_TARGETS or any(
            type(value) not in (int, float) or not math.isfinite(value) for value in target
        ):
            raise CaptureError("targets must be finite scalar or nonempty numeric vectors")
        if targets and len(target) != len(targets[0]):
            raise CaptureError("target width differs between cases")
        targets.append([float(value) for value in target])
        descriptor = case["frames"]
        if not isinstance(descriptor, dict) or set(descriptor) != {"path", "blake3"}:
            raise CaptureError("frame descriptors require exactly path and blake3")
        local, digest = descriptor["path"], descriptor["blake3"]
        if (
            not isinstance(local, str) or not local or len(local) > 4096 or "\x00" in local
            or not isinstance(digest, str) or not _DIGEST.fullmatch(digest)
        ):
            raise CaptureError("invalid frame path or digest")
        local = Path(local)
        paths.append(local if local.is_absolute() else path.parent / local)

    # Reuse the fitter's complete split/selection contract before opening any
    # tensor or starting a worker. These two placeholders are never opened.
    fit_document = {
        "schema": FIT_INPUT_SCHEMA, "tap": document["tap"], "groups": groups,
        "split": document["split"],
        "latents": {"path": "unused.npy", "blake3": "0" * 64},
        "targets": {"path": "unused.npy", "blake3": "0" * 64},
    }
    for key in ("tap_selection", "model_weight_id"):
        if key in document:
            fit_document[key] = document[key]
    _, _, split = _fit_manifest(json.dumps(fit_document).encode("utf-8"), path)
    return document, paths, targets, split


def _identities(model_dir):
    # The script/config are bounded and pinned, but these are not weight
    # digests or an attestation of arbitrary checkpoint implementation code.
    result = {
        "worker_script_blake3": hash_bytes(_metadata_bytes(Path(__file__).with_name("nexar_wm_worker.py"))),
        "checkpoint_reference_verified": False,
    }
    config = model_dir / "config.json"
    if os.path.lexists(config):
        result["checkpoint_config_blake3"] = hash_bytes(_metadata_bytes(config))
    return result


def _capture_dataset(
    *, manifest, model_dir, out_dir, mark, seed, device, wall_time_s,
    input_quota_bytes, output_quota_bytes, per_forward_output_quota_bytes,
):
    started = time.monotonic()
    for value, label in (
        (input_quota_bytes, "input_quota_bytes"), (output_quota_bytes, "output_quota_bytes"),
        (per_forward_output_quota_bytes, "per_forward_output_quota_bytes"),
    ):
        _quota(value, label)
    if type(seed) is not int or not 0 <= seed <= 2**64 - 1:
        raise CaptureError("seed must be an unsigned 64-bit integer")
    if (
        type(wall_time_s) not in (int, float) or not math.isfinite(wall_time_s)
        or not 0 < wall_time_s <= 3600
    ):
        raise CaptureError("wall-time limit must be positive and at most one hour")
    if device not in ("cpu", "mps", "cuda"):
        raise CaptureError("unsupported capture device")
    for value in (manifest, model_dir, out_dir):
        if not isinstance(value, (str, os.PathLike)) or not os.fspath(value):
            raise CaptureError("capture requires local input, checkpoint and output paths")
    manifest, model_dir, out_dir = Path(manifest), Path(model_dir), Path(out_dir)
    deadline = started + float(wall_time_s)

    def checkpoint(client=None):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise CaptureError("checkpoint capture exceeded its wall-time limit")
        if client is not None:
            client.timeout_s = remaining
        return remaining

    checkpoint()
    if os.path.lexists(out_dir):
        raise CaptureError("output directory must be new")
    payload = _metadata_bytes(manifest)
    if len(payload) > input_quota_bytes:
        raise CaptureError("input manifest exceeds the input byte quota")
    manifest_identity = {"blake3": hash_bytes(payload), "bytes": len(payload), "schema": INPUT_SCHEMA}
    document, paths, target_rows, split = _manifest(payload, manifest)
    del payload
    lineage_paths = {"manifest": manifest, **{f"frames_{i:04d}": p for i, p in enumerate(paths)}}
    derived_mark, lineage_sources = _lineage(mark, lineage_paths, model_dir)
    identities = _identities(model_dir)
    checkpoint()
    # The input manifest binds every frame digest transitively. This avoids
    # repeating a potentially large frame inventory in every mark sidecar.
    parents = sorted(
        {manifest_identity["blake3"]}
        | {item["blake3"] for item in lineage_sources}
        | {value for key, value in identities.items() if key.endswith("_blake3")}
    )
    if len(parents) > 1024:
        raise CaptureError("capture lineage exceeds its parent-digest bound")
    mark_document = {**derived_mark, "parents": parents}
    artifacts, written = {}, {}
    retained_bytes, metadata_bytes, row_metadata_bytes = 0, 0, 0
    input_bytes = manifest_identity["bytes"]
    source_frames, staged, rows, pooled = [], [], [], []
    out_dir.mkdir(mode=0o700, parents=True, exist_ok=False)
    scratch = out_dir / "worker"
    scratch.mkdir(mode=0o700)

    def charge(size, *, metadata=False):
        nonlocal retained_bytes, metadata_bytes
        checkpoint()
        if retained_bytes + size > output_quota_bytes:
            raise CaptureError("capture bundle exceeds its output byte quota")
        if metadata and metadata_bytes + size > MAX_METADATA_BYTES:
            raise CaptureError("capture bundle exceeds its generated metadata byte quota")
        retained_bytes += size
        if metadata:
            metadata_bytes += size

    def json_bytes(value, limit=None):
        checkpoint()
        if limit is None:
            limit = min(output_quota_bytes - retained_bytes, MAX_METADATA_BYTES - metadata_bytes)
        contents = bytearray()
        for chunk in json.JSONEncoder(sort_keys=True, indent=2, allow_nan=False).iterencode(value):
            checkpoint()
            encoded = chunk.encode("utf-8")
            if len(contents) + len(encoded) + 1 > limit:
                raise CaptureError("generated metadata exceeds its remaining byte quota")
            contents.extend(encoded)
        contents.append(10)
        return bytes(contents)

    def write_bytes(name, contents, *, metadata=False, inventory=True):
        charge(len(contents), metadata=metadata)
        descriptor = {"name": name, "blake3": hash_bytes(contents), "bytes": len(contents)}
        with (out_dir / name).open("xb") as handle:
            if handle.write(contents) != len(contents):
                raise CaptureError("incomplete output file write")
        written[name] = descriptor
        if inventory:
            artifacts[name] = descriptor
        checkpoint()
        return descriptor

    def write_mark(name):
        write_bytes(name + ".mark.json", json_bytes(mark_document), metadata=True, inventory=False)

    def record_worker(descriptor, size=None, *, prepaid=False):
        name = "worker/" + descriptor["name"]
        if name in written:
            raise CaptureError("worker reused an output filename")
        size = descriptor.get("bytes") if size is None else size
        if type(size) is not int or size < 0:
            raise CaptureError("worker output has an invalid byte length")
        if not prepaid:
            charge(size)
        item = {"name": name, "blake3": descriptor["blake3"], "bytes": size}
        written[name] = artifacts[name] = item
        write_mark(name)
        return item

    def write_array(name, array):
        checkpoint()
        size = _npy_size(array, np)
        if size > MAX_ARRAY_BYTES or size > output_quota_bytes - retained_bytes:
            raise CaptureError("generated array exceeds its remaining byte bound")
        with io.BytesIO() as buffer:
            np.save(buffer, np.ascontiguousarray(array, dtype="<f8"), allow_pickle=False)
            contents = buffer.getvalue()
        descriptor = write_bytes(name, contents)
        write_mark(name)
        return descriptor

    client = WorkerClient(
        model_dir=model_dir, scratch_dir=scratch, device=device, mode="nexar-hf",
        timeout_s=checkpoint(),
    )
    tap_shape, tap_dtype, heads, selection, description = None, None, None, None, None
    try:
        # Stage the exact immutable snapshots that passed digest, finite-data
        # and quota checks. The worker process is not started during staging.
        for index, (case, path) in enumerate(zip(document["cases"], paths, strict=True)):
            checkpoint(client)
            payload, digest = _snapshot_file(
                path, maximum=min(input_quota_bytes - input_bytes, output_quota_bytes - retained_bytes),
                deadline=deadline,
            )
            if digest != case["frames"]["blake3"]:
                raise CaptureError("frame digest differs from the capture manifest")
            dtype, shape, _, _, _ = _npy_metadata(payload, deadline=deadline)
            input_bytes += len(payload)
            source_frames.append({"blake3": digest, "bytes": len(payload), "dtype": dtype, "shape": list(shape)})
            descriptor = client._stage(f"frames_{index:04d}.npy", payload, deadline=deadline, digest=digest)
            record_worker(descriptor, len(payload))
            staged.append(descriptor)
            del payload
        checkpoint(client)
        with client:
            response = client.request("describe", "describe", output_quota_bytes=1)
            checkpoint(client)
            description, heads, selection = _validate_description(
                response, document["tap"], [document["tap"]], require_write=False,
            )
            if "tap_selection" in document and document["tap_selection"] != selection:
                raise CaptureError("declared tap selection differs from the checkpoint")
            # Every window must satisfy the declared input contract before the
            # first forward pass; no implicit reshaping or video preprocessing.
            for descriptor in staged:
                checkpoint(client)
                _validate_frames(client.read_array(descriptor), description, np)
            for index, (case, descriptor) in enumerate(zip(document["cases"], staged, strict=True)):
                checkpoint(client)
                quota = min(per_forward_output_quota_bytes, output_quota_bytes - retained_bytes)
                if quota <= 0:
                    raise CaptureError("capture output quota exhausted before inference")
                response = client.request(
                    "infer", f"capture_{index:04d}", inputs=[descriptor],
                    params={"seed": str(seed), "tap_layers": [document["tap"]], "init": "pretrained", "init_seed": "0"},
                    output_quota_bytes=quota,
                )
                checkpoint(client)
                if response.get("initialization") != {"mode": "pretrained"}:
                    raise CaptureError("inference initialization differs from the requested checkpoint mode")

                def read_array(item):
                    checkpoint(client)
                    array = client.read_array(item)
                    checkpoint(client)
                    return array

                arrays, descriptors = _response_arrays(read_array, response, heads, [document["tap"]], np)
                latent = arrays[("tap", document["tap"])]
                if (
                    not 1 <= latent.ndim <= 6 or any(size == 0 for size in latent.shape)
                    or not 1 <= latent.shape[-1] <= MAX_FEATURES
                    or len(target_rows[0]) > latent.shape[-1]
                ):
                    raise CaptureError("captured tap has empty axes or incompatible feature/target width")
                if tap_shape is None:
                    tap_shape, tap_dtype = latent.shape, latent.dtype.str
                elif latent.shape != tap_shape or latent.dtype.str != tap_dtype:
                    raise CaptureError("captured tap shape or dtype changed between windows")
                with np.errstate(over="raise", invalid="raise"):
                    vector = np.mean(latent, axis=tuple(range(latent.ndim - 1)), dtype=np.float64)
                if not np.isfinite(vector).all():
                    raise CaptureError("pooled latent exceeds finite numeric bounds")
                pooled.append(vector)
                # The worker has already written the entire response. Reserve
                # all of those bytes before adding even the first sidecar.
                charge(sum(item["bytes"] for item in descriptors.values()))
                outputs = {key: record_worker(item, prepaid=True) for key, item in descriptors.items()}
                row = {
                    "name": case["name"], "group_id": case["group_id"], "row": index,
                    "job_id": response["job_id"], "initialization": {"mode": "pretrained"},
                    "frames": artifacts["worker/" + descriptor["name"]],
                    "tap": {**outputs[("tap", document["tap"])], "shape": list(tap_shape), "dtype": tap_dtype},
                    "heads": {
                        name: {
                            "kind": declaration["kind"], "shape": declaration["output_shape"],
                            "output": outputs[("head", name)],
                        }
                        for name, declaration in heads.items()
                    },
                }
                row_metadata_bytes += len(json_bytes(row, MAX_METADATA_BYTES - row_metadata_bytes))
                rows.append(row)
                del arrays, descriptors, outputs, latent, vector
                checkpoint(client)
            shutdown = client.request("shutdown", "shutdown", output_quota_bytes=1)
            checkpoint()
    finally:
        client.close()

    def recheck_metadata():
        checkpoint()
        current = _metadata_bytes(manifest)
        if len(current) != manifest_identity["bytes"] or hash_bytes(current) != manifest_identity["blake3"]:
            raise CaptureError("capture manifest changed during checkpoint inference")
        if _identities(model_dir) != identities:
            raise CaptureError("worker or checkpoint configuration changed during capture")
        final_mark, final_sources = _lineage(mark, lineage_paths, model_dir)
        if final_mark != derived_mark or final_sources != lineage_sources:
            raise CaptureError("privacy or licence lineage changed during capture")
        checkpoint()

    def recheck():
        for path, expected in zip(paths, source_frames, strict=True):
            current, digest = _snapshot_file(path, maximum=expected["bytes"], deadline=deadline)
            if len(current) != expected["bytes"] or digest != expected["blake3"]:
                raise CaptureError("input frames changed during checkpoint inference")
            del current
            checkpoint()
        recheck_metadata()

    recheck()
    latent_descriptor = write_array("latents.npy", np.stack(pooled))
    del pooled
    target_descriptor = write_array("targets.npy", np.asarray(target_rows, dtype=np.float64))
    fit_inputs = {
        "schema": FIT_INPUT_SCHEMA, "tap": document["tap"], "tap_selection": selection,
        "latents": {"path": latent_descriptor["name"], "blake3": latent_descriptor["blake3"]},
        "targets": {"path": target_descriptor["name"], "blake3": target_descriptor["blake3"]},
        "groups": split["row_groups"], "split": document["split"],
    }
    if "model_weight_id" in document:
        fit_inputs["model_weight_id"] = document["model_weight_id"]
    fit_descriptor = write_bytes("fit-inputs.json", json_bytes(fit_inputs), metadata=True)
    write_mark("fit-inputs.json")
    write_mark("capture.json")
    report = {
        "schema": CAPTURE_SCHEMA, "tap": document["tap"], "tap_selection": selection,
        "declared_tap_selection": document.get("tap_selection"),
        "declared_model_weight_id": document.get("model_weight_id"),
        "model_identity_attested": False, "group_provenance_attested": False,
        "identities": identities, "description": description,
        "pooling": {
            "method": "mean", "feature_axis": -1, "reduced_axes": list(range(len(tap_shape) - 1)),
            "source_shape": list(tap_shape), "source_dtype": tap_dtype, "output_dtype": "<f8",
            "one_row_per_window": True, "token_level_erasure_verified": False,
        },
        "settings": {
            "seed": str(seed), "device": device, "wall_time_s": float(wall_time_s),
            "input_quota_bytes": input_quota_bytes, "output_quota_bytes": output_quota_bytes,
            "per_forward_output_quota_bytes": per_forward_output_quota_bytes,
            "generated_metadata_limit_bytes": MAX_METADATA_BYTES,
        },
        "inputs": {"manifest": manifest_identity, "frames": source_frames},
        "split": split, "rows": rows, "latents": latent_descriptor, "targets": target_descriptor,
        "fit_inputs": fit_descriptor, "artifacts": dict(artifacts), "shutdown": shutdown,
        "mark": derived_mark, "declared_dataset_scope": mark, "lineage_sources": lineage_sources,
        "authorization": _authorization(),
        "scope": "checkpoint observations with declared groups; no fitted model or causal-use verdict",
    }
    pending = "capture.pending.json"
    write_bytes(pending, json_bytes(report), metadata=True, inventory=False)
    recheck()
    # Authenticate retained worker outputs, generated matrices, metadata and
    # sidecars once more after successful shutdown, within the same deadline.
    for name, expected in written.items():
        current, digest = _snapshot_file(out_dir / name, maximum=expected["bytes"], deadline=deadline)
        if len(current) != expected["bytes"] or digest != expected["blake3"]:
            raise CaptureError("a retained capture artifact changed before publication")
        del current
        checkpoint()
    # The retained-array scan can be long. Recheck the bounded source metadata
    # immediately before publication so a late mark/configuration change fails.
    recheck_metadata()
    os.link(out_dir / pending, out_dir / "capture.json")
    try:
        (out_dir / pending).unlink()
    except OSError:
        pass
    return report


def capture_dataset(
    *, manifest, model_dir, out_dir, mark, seed=42, device="cpu", wall_time_s=300,
    input_quota_bytes=DEFAULT_INPUT_QUOTA_BYTES, output_quota_bytes=DEFAULT_OUTPUT_QUOTA_BYTES,
    per_forward_output_quota_bytes=DEFAULT_PER_FORWARD_OUTPUT_QUOTA_BYTES,
):
    """Create a new authenticated capture bundle and fitter-compatible manifest.

    Input bytes include the manifest and original frame snapshots. Retained
    copies, worker arrays, pooled arrays, JSON and sidecars all consume one
    aggregate output quota; generated metadata additionally has an 8 MiB cap.
    A failed capture leaves no successful capture.json.
    """
    try:
        return _capture_dataset(
            manifest=manifest, model_dir=model_dir, out_dir=out_dir, mark=mark, seed=seed,
            device=device, wall_time_s=wall_time_s, input_quota_bytes=input_quota_bytes,
            output_quota_bytes=output_quota_bytes,
            per_forward_output_quota_bytes=per_forward_output_quota_bytes,
        )
    except CaptureError:
        raise
    except (ClientError, ExperimentError, FitError) as error:
        raise CaptureError(str(error)) from None
    except (OSError, TypeError, ValueError, OverflowError, MemoryError, FloatingPointError):
        raise CaptureError("local checkpoint capture input or output operation failed") from None


class _ArgumentParser(argparse.ArgumentParser):
    def error(self, message):
        raise CaptureError("invalid checkpoint capture arguments; use --help")


def main(argv=None):
    parser = _ArgumentParser(description=__doc__)
    for flag in ("manifest", "model-dir", "out-dir", "mark"):
        parser.add_argument("--" + flag, required=True)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--device", choices=("cpu", "mps", "cuda"), default="cpu")
    parser.add_argument("--wall-time-s", type=float, default=300)
    parser.add_argument("--input-quota-bytes", type=int, default=DEFAULT_INPUT_QUOTA_BYTES)
    parser.add_argument("--output-quota-bytes", type=int, default=DEFAULT_OUTPUT_QUOTA_BYTES)
    parser.add_argument("--per-forward-output-quota-bytes", type=int, default=DEFAULT_PER_FORWARD_OUTPUT_QUOTA_BYTES)
    try:
        report = capture_dataset(**vars(parser.parse_args(argv)))
    except CaptureError as error:
        print(json.dumps({"schema": CAPTURE_SCHEMA, "status": "refused", "message": str(error)}), file=sys.stderr)
        return 2
    print(json.dumps({
        "schema": CAPTURE_SCHEMA, "status": "ok", "report": "capture.json",
        "fit_inputs": "fit-inputs.json", "rows": len(report["rows"]),
    }))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

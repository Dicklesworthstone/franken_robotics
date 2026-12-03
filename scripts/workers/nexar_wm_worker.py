#!/usr/bin/env python3
"""
Hermetic Track-A World Model Worker speaking `frob.wm.ipc/1` (UWM-01, UWM-02, ADR-WM-01).

Protocol (`frob.wm.ipc/1`):
  stdin:  [u32 LE length][UTF-8 canonical JSON request]
          {"schema":"frob.wm.ipc/1","frames_npy":"...","out_dir":"...","seed":42,"tap_layers":[...]}
  stdout: [u32 LE length][UTF-8 canonical JSON response]
          {"schema":"frob.wm.ipc/1","speed_mps":...,"collision_risk":...,"model_mode":...}

Modes:
  --mode synthetic   Deterministic zero-dependency pure-stdlib mode for CI / offline E2E.
  --mode nexar-hf    Loads Nexar's 1B open-weights checkpoint from --model-dir (${BIG_SCRATCH}/nexar-1b)
                     with torch.use_deterministic_algorithms(True), hooks data-driven tap_layers,
                     and saves `.npy` activation arrays to out_dir for Rust LatentCache ingestion.

Without --serve the original one-request protocol remains supported. With --serve,
the worker accepts describe/infer/infer-edit/shutdown jobs until shutdown or clean EOF. Jobs
use scratch-relative input names and BLAKE3 digests, never request-supplied host
paths. BLAKE3 uses the checked-in, pure-stdlib implementation in
tools/oracle/design_canon/blake3_ref.py; no Python packages are needed in synthetic
mode. Live checkpoint inference still requires its optional ML dependencies.
"""

import argparse
import ast
from collections.abc import Mapping
from contextlib import redirect_stdout
from copy import copy
import gc
import hashlib
import importlib.util
import io
import json
import math
import os
from pathlib import Path
import random
import re
import stat
import struct
import sys

MAX_IPC_FRAME_BYTES = 16 * 1024 * 1024
MAX_JOB_FRAME_BYTES = 1024 * 1024
MAX_ARRAY_BYTES = 256 * 1024 * 1024
MAX_NPY_HEADER_BYTES = 64 * 1024
MAX_DECLARED_HEADS = 256
MAX_TAP_OUTPUT_DEPTH = 16
HEAD_KINDS = frozenset(("speed", "ego-path", "collision-risk", "trajectories", "action", "other"))
DEFAULT_OUTPUT_QUOTA_BYTES = 512 * 1024 * 1024
MAX_OUTPUT_QUOTA_BYTES = 16 * 1024 * 1024 * 1024
SCHEMA = "frob.wm.ipc/1"
_NAME = re.compile(r"[A-Za-z0-9_.-]{1,128}\Z")
_BLAKE3 = None


class WorkerError(Exception):
    """A bounded protocol diagnostic which never includes an input value or path."""

    def __init__(self, status: str, message: str):
        super().__init__(message)
        self.status = status


def authorization() -> dict:
    return {
        "execution_authorized": False,
        "hardware_safety_signoff": False,
        "sim_to_real_certified": False,
    }


def _blake3_module():
    global _BLAKE3
    if _BLAKE3 is None:
        path = Path(__file__).resolve().parents[2] / "tools/oracle/design_canon/blake3_ref.py"
        spec = importlib.util.spec_from_file_location("frob_worker_blake3", path)
        if spec is None or spec.loader is None:
            raise WorkerError("worker-error", "BLAKE3 implementation is unavailable")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        _BLAKE3 = module
    return _BLAKE3


def _name(value, *, limit: int = 128) -> str:
    if (
        not isinstance(value, str)
        or len(value) > limit
        or not _NAME.fullmatch(value)
        or ".." in value
        or value == "."
    ):
        raise WorkerError("invalid-request", "invalid scratch-relative name")
    return value


def _u64(value) -> int:
    # The existing Rust canonical writer encodes integers above 2**53 as strings.
    if isinstance(value, str) and re.fullmatch(r"0|[1-9][0-9]{0,19}", value):
        value = int(value)
    if type(value) is not int or not 0 <= value < 2**64:
        raise WorkerError("invalid-request", "expected an unsigned 64-bit integer")
    return value


def _unique_object(pairs) -> dict:
    result = {}
    for key, value in pairs:
        if key in result:
            raise WorkerError("invalid-request", "duplicate JSON object key")
        result[key] = value
    return result


def _reject_constant(_value):
    raise WorkerError("invalid-request", "non-finite JSON number")


def _decode_request(payload: bytes) -> dict:
    try:
        request = json.loads(
            payload.decode("utf-8"),
            object_pairs_hook=_unique_object,
            parse_constant=_reject_constant,
        )
    except (UnicodeDecodeError, json.JSONDecodeError, RecursionError, ValueError):
        raise WorkerError("invalid-request", "malformed JSON request") from None
    if not isinstance(request, dict) or request.get("schema") != SCHEMA:
        raise WorkerError("invalid-request", "expected a frob.wm.ipc/1 object")
    return request


def _read_exact(stream, size: int) -> bytes:
    chunks = bytearray()
    while len(chunks) < size:
        chunk = stream.read(size - len(chunks))
        if not chunk:
            break
        chunks.extend(chunk)
    return bytes(chunks)


def _read_frame(stream, *, cap: int, allow_eof: bool):
    prefix = _read_exact(stream, 4)
    if not prefix and allow_eof:
        return None
    if len(prefix) != 4:
        raise WorkerError("invalid-frame", "missing 4-byte length prefix")
    size = struct.unpack("<I", prefix)[0]
    if size == 0 or size > cap:
        raise WorkerError("invalid-frame", "request payload exceeds frame bounds")
    payload = _read_exact(stream, size)
    if len(payload) != size:
        raise WorkerError("invalid-frame", "truncated request payload")
    return payload


def _write_frame(stream, response: dict, *, cap: int) -> None:
    payload = json.dumps(response, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("utf-8")
    if len(payload) > cap:
        raise WorkerError("output-quota-exceeded", "response exceeds frame bounds")
    stream.write(struct.pack("<I", len(payload)))
    stream.write(payload)
    stream.flush()


def _safe_layer_filename(layer: str) -> str:
    if not layer or ".." in layer or "\\" in layer or "\x00" in layer:
        raise ValueError(f"unsafe tap_layer name `{layer}`")
    return layer.replace("/", "_") + ".npy"


def _npy_f64_header(shape: tuple) -> bytes:
    if len(shape) == 1:
        shape_str = f"({shape[0]},)"
    else:
        shape_str = "(" + ", ".join(str(d) for d in shape) + ")"
    hdr = f"{{'descr': '<f8', 'fortran_order': False, 'shape': {shape_str}, }}"
    pad = (64 - ((10 + len(hdr) + 1) % 64)) % 64
    hdr_bytes = (hdr + " " * pad + "\n").encode("ascii")
    return b"\x93NUMPY\x01\x00" + struct.pack("<H", len(hdr_bytes)) + hdr_bytes


def write_npy_f64(path: str, shape: tuple, values: list[float], *, exclusive: bool = False) -> None:
    with open(path, "xb" if exclusive else "wb") as f:
        f.write(_npy_f64_header(shape))
        f.write(struct.pack(f"<{len(values)}d", *values))


def read_npy_bytes_digest(path: str) -> bytes:
    with open(path, "rb") as f:
        return hashlib.blake2b(f.read(), digest_size=32).digest()


def run_synthetic(req: dict, latent_dim: int, *, frames_digest=None, output_names=None) -> dict:
    frames_path = req["frames_npy"]
    out_dir = req["out_dir"]
    seed = int(req.get("seed", 0))
    tap_layers = req.get("tap_layers", [])
    os.makedirs(out_dir, exist_ok=True)

    digest = frames_digest if frames_digest is not None else read_npy_bytes_digest(frames_path)
    base_val = struct.unpack("<Q", digest[:8])[0] / float(2**64)
    speed_mps = round(5.0 + 20.0 * base_val, 6)
    collision_risk = round(0.05 + 0.85 * ((base_val * 3.17) % 1.0), 6)

    for l_idx, layer in enumerate(tap_layers):
        vals = [
            math.sin(base_val * 6.2831853 + 0.31 * j + 0.17 * l_idx + 1e-4 * (seed & 0xFF))
            for j in range(latent_dim)
        ]
        safe_name = output_names[layer] if output_names is not None else _safe_layer_filename(layer)
        write_npy_f64(
            os.path.join(out_dir, safe_name), (1, latent_dim), vals,
            exclusive=output_names is not None,
        )

    return {
        "schema": "frob.wm.ipc/1",
        "model_mode": "synthetic",
        "speed_mps": speed_mps,
        "collision_risk": collision_risk,
        "authorization": {
            "execution_authorized": False,
            "hardware_safety_signoff": False,
            "sim_to_real_certified": False,
        },
    }


def _seed_nexar(seed: int) -> None:
    """Seed construction and inference separately, including custom checkpoint code."""
    import numpy as np
    import torch

    random.seed(seed)
    np.random.seed(seed % 2**32)
    torch.manual_seed(seed)
    if torch.cuda.is_available():
        torch.cuda.manual_seed_all(seed)
    torch.use_deterministic_algorithms(True)


def _nexar_scalar(outputs, name: str) -> float:
    """Missing heads are an adapter mismatch, never an observed zero."""
    try:
        value = outputs[name] if isinstance(outputs, Mapping) else getattr(outputs, name)
    except (KeyError, AttributeError):
        raise WorkerError("worker-error", "model omitted a required scalar head") from None
    if value is None or isinstance(value, (bool, str, bytes)):
        raise WorkerError("worker-error", "model returned an invalid scalar head")
    try:
        return float(value)
    except (TypeError, ValueError, OverflowError):
        raise WorkerError("worker-error", "model returned an invalid scalar head") from None


def _read_npy_bytes(payload: bytes):
    """Read only bounded numeric NPY v1/v2 bytes; never reopen an authenticated path."""
    import numpy as np

    if len(payload) > MAX_ARRAY_BYTES or len(payload) < 10 or payload[:6] != b"\x93NUMPY":
        raise WorkerError("invalid-input", "array is not a bounded NPY file")
    version = payload[6:8]
    if version == b"\x01\x00":
        prefix, header_size = 10, struct.unpack_from("<H", payload, 8)[0]
    elif version == b"\x02\x00" and len(payload) >= 12:
        prefix, header_size = 12, struct.unpack_from("<I", payload, 8)[0]
    else:
        raise WorkerError("invalid-input", "unsupported NPY version")
    if not 0 < header_size <= MAX_NPY_HEADER_BYTES or prefix + header_size > len(payload):
        raise WorkerError("invalid-input", "NPY header exceeds bounds")
    raw_header = payload[prefix:prefix + header_size]
    if not raw_header.endswith(b"\n"):
        raise WorkerError("invalid-input", "invalid NPY header")
    try:
        syntax = ast.parse(raw_header.decode("latin1").strip(), mode="eval").body
        if not isinstance(syntax, ast.Dict) or len(syntax.keys) != 3:
            raise ValueError
        keys = [ast.literal_eval(key) for key in syntax.keys]
        if len(set(keys)) != 3 or set(keys) != {"descr", "fortran_order", "shape"}:
            raise ValueError
        header = ast.literal_eval(syntax)
    except (ValueError, TypeError, SyntaxError, RecursionError):
        raise WorkerError("invalid-input", "invalid NPY header") from None
    dtype, shape = header["descr"], header["shape"]
    if dtype not in ("<f4", "<f8") or type(header["fortran_order"]) is not bool:
        raise WorkerError("invalid-input", "unsupported NPY dtype or layout")
    if not isinstance(shape, tuple) or len(shape) > 6:
        raise WorkerError("invalid-input", "NPY rank exceeds bounds")
    elements = 1
    itemsize = 4 if dtype == "<f4" else 8
    for dimension in shape:
        if type(dimension) is not int or not 0 <= dimension <= 2**31:
            raise WorkerError("invalid-input", "NPY dimension exceeds bounds")
        elements *= dimension
        if elements > MAX_ARRAY_BYTES // itemsize:
            raise WorkerError("invalid-input", "NPY shape exceeds byte limit")
    offset = prefix + header_size
    if offset + elements * itemsize != len(payload):
        raise WorkerError("invalid-input", "NPY data length does not match its shape")
    try:
        array = np.frombuffer(payload, dtype=dtype, count=elements, offset=offset).reshape(
            shape, order="F" if header["fortran_order"] else "C",
        )
    except (ValueError, OverflowError):
        raise WorkerError("invalid-input", "NPY shape cannot be represented") from None
    if not np.isfinite(array).all():
        raise WorkerError("invalid-input", "array contains non-finite values")
    return array


def _declared_input(model):
    """Validate the checkpoint's tensor boundary without inventing preprocessing."""
    configuration = model.config.to_dict()
    if not isinstance(configuration, dict):
        raise WorkerError("invalid-configuration", "invalid model configuration")
    if "input" not in configuration:
        # Old checkpoints did not declare an input contract. Their caller's
        # numeric dtype and shape remain unchanged; describe reports no facts.
        return None
    declared = configuration["input"]
    if not isinstance(declared, dict) or not {"dtype", "rank"} <= set(declared):
        raise WorkerError("invalid-configuration", "input declaration is incomplete")
    dtype, rank = declared["dtype"], declared["rank"]
    if dtype not in ("<f4", "<f8") or type(rank) is not int or not 0 <= rank <= 6:
        raise WorkerError("invalid-configuration", "invalid declared input dtype or rank")
    result = dict(declared)
    if "shape" in declared:
        shape = declared["shape"]
        if not isinstance(shape, list) or len(shape) != rank:
            raise WorkerError("invalid-configuration", "declared input shape does not match rank")
        elements = 1
        for dimension in shape:
            if type(dimension) is not int or not 0 <= dimension <= 2**31:
                raise WorkerError("invalid-configuration", "invalid declared input dimension")
            elements *= dimension
            if elements > MAX_ARRAY_BYTES // (4 if dtype == "<f4" else 8):
                raise WorkerError("invalid-configuration", "declared input exceeds array bounds")
        result["shape"] = list(shape)
    return result


def _prepare_model_input(frames, model):
    """Keep tensor axes exact and perform only the checkpoint's declared dtype cast."""
    import numpy as np

    declared = _declared_input(model)
    if (
        not isinstance(frames, np.ndarray)
        or frames.dtype not in (np.dtype("<f4"), np.dtype("<f8"))
        or frames.ndim > 6
        or any(dimension > 2**31 for dimension in frames.shape)
    ):
        raise WorkerError("invalid-input", "unsupported model input tensor")
    dtype = frames.dtype
    if declared is not None:
        if frames.ndim != declared["rank"]:
            raise WorkerError("invalid-input", "input rank does not match the model declaration")
        if "shape" in declared and frames.shape != tuple(declared["shape"]):
            raise WorkerError("invalid-input", "input shape does not match the model declaration")
        dtype = np.dtype(declared["dtype"])
    # Check both the incoming storage and the converted allocation. In
    # particular, an admitted f32 buffer may double in size when promoted.
    if frames.nbytes > MAX_ARRAY_BYTES or frames.size > MAX_ARRAY_BYTES // dtype.itemsize:
        raise WorkerError("invalid-input", "model input exceeds array bounds")
    try:
        with np.errstate(over="raise", invalid="raise"):
            # Own writable, contiguous bytes for Torch while preserving rank,
            # including scalar arrays; never squeeze, reshape, resize or scale.
            prepared = np.array(frames, dtype=dtype, order="C", copy=True)
    except (FloatingPointError, OverflowError):
        raise WorkerError("invalid-input", "input cannot be represented in the declared dtype") from None
    if not np.isfinite(prepared).all():
        raise WorkerError("invalid-input", "model input contains non-finite values")
    return prepared


def _declared_output_path(path, kind):
    """Copy a bounded, literal path shared by tap and prediction selectors."""
    if not isinstance(path, list) or len(path) > MAX_TAP_OUTPUT_DEPTH:
        raise WorkerError("invalid-configuration", f"{kind} output path exceeds bounds or is not a list")
    for component in path:
        if not (
            isinstance(component, str) and len(component) <= 128
            or type(component) is int and 0 <= component <= 2**31
        ):
            raise WorkerError("invalid-configuration", f"invalid {kind} output path component")
    return list(path)


def _declared_heads(model):
    """None preserves legacy scalars; an explicit empty list means no heads."""
    configuration = model.config.to_dict()
    if not isinstance(configuration, dict):
        raise WorkerError("invalid-configuration", "invalid model configuration")
    if "heads" not in configuration:
        return None
    heads = configuration["heads"]
    if not isinstance(heads, list) or len(heads) > MAX_DECLARED_HEADS:
        raise WorkerError("invalid-configuration", "invalid declared head list")
    declared, names = [], set()
    for head in heads:
        if not isinstance(head, dict) or not {"name", "kind", "output_shape"} <= set(head):
            raise WorkerError("invalid-configuration", "head declaration is incomplete")
        try:
            name = _name(head["name"])
        except WorkerError:
            raise WorkerError("invalid-configuration", "invalid declared head name") from None
        if name in names:
            raise WorkerError("invalid-configuration", "declared head names are not unique")
        names.add(name)
        kind, shape = head["kind"], head["output_shape"]
        if not isinstance(kind, str) or kind not in HEAD_KINDS:
            raise WorkerError("invalid-configuration", "invalid declared head kind")
        if not isinstance(shape, list) or len(shape) > 6:
            raise WorkerError("invalid-configuration", "invalid declared head shape")
        elements = 1
        for dimension in shape:
            if type(dimension) is not int or not 0 <= dimension <= 2**31:
                raise WorkerError("invalid-configuration", "invalid declared head dimension")
            elements *= dimension
            if elements > MAX_ARRAY_BYTES // 8:
                raise WorkerError("invalid-configuration", "declared head exceeds array bounds")
        for field in ("unit", "frame"):
            if field in head and not isinstance(head[field], str):
                raise WorkerError("invalid-configuration", "invalid declared head metadata")
        description = {**head, "output_shape": list(shape)}
        if "output_path" in head:
            description["output_path"] = _declared_output_path(head["output_path"], "head")
        declared.append(description)
    return declared


def _scalar_aliases(heads):
    """Scalar fields the Rust launcher can consume, keyed by checkpoint output name."""
    aliases = {}
    for alias, kind, unit in (("speed_mps", "speed", "m/s"), ("collision_risk", "collision-risk", "1")):
        eligible = [head for head in heads if head["kind"] == kind
                    and head.get("unit") == unit and head["output_shape"] == []]
        if len(eligible) == 1:
            aliases[eligible[0]["name"]] = alias
    return aliases


def _head_array(outputs, head):
    """Resolve a declared output name or path and preserve its rank exactly."""
    import numpy as np
    import torch

    if "output_path" in head:
        value, _ = _select_tap_output(outputs, head["output_path"], writable=False, kind="head")
    else:
        try:
            value = outputs[head["name"]] if isinstance(outputs, Mapping) else getattr(outputs, head["name"])
        except (KeyError, AttributeError):
            raise WorkerError("worker-error", "model omitted a declared head") from None
    if torch.is_tensor(value):
        if not value.is_floating_point():
            raise WorkerError("worker-error", "declared head must contain floating values")
        shape, elements = tuple(value.shape), value.numel()
    elif isinstance(value, (np.ndarray, np.floating, float)):
        value = np.asarray(value)
        if value.dtype.kind != "f":
            raise WorkerError("worker-error", "declared head must contain floating values")
        shape, elements = value.shape, value.size
    else:
        raise WorkerError("worker-error", "declared head must contain floating values")
    if shape != tuple(head["output_shape"]):
        raise WorkerError("worker-error", "head shape does not match its declaration")
    if elements * 8 > MAX_ARRAY_BYTES:
        raise WorkerError("output-quota-exceeded", "head array exceeds byte limit")
    if torch.is_tensor(value):
        value = value.detach().to("cpu", dtype=torch.float64).numpy()
    try:
        with np.errstate(over="raise", invalid="raise"):
            # Unlike ascontiguousarray, array(copy=True) retains scalar shape ().
            array = np.array(value, dtype=np.float64, order="C", copy=True)
    except (FloatingPointError, OverflowError):
        raise WorkerError("worker-error", "head cannot be represented as finite f64") from None
    if not np.isfinite(array).all():
        raise WorkerError("worker-error", "model produced a non-finite head")
    return array


def _tap_capabilities(configuration, named):
    """Validate module names and optional literal paths into structured outputs."""
    if "taps" not in configuration:
        return {"read": [name for name in named if name], "write": []}
    taps = configuration["taps"]
    if not isinstance(taps, dict):
        raise WorkerError("invalid-configuration", "invalid declared tap capabilities")
    declared = {}
    for kind in ("read", "write"):
        names = taps.get(kind, [])
        if not isinstance(names, list) or any(not isinstance(name, str) or not name for name in names):
            raise WorkerError("invalid-configuration", "invalid declared tap capabilities")
        if len(names) != len(set(names)) or any(name not in named for name in names):
            raise WorkerError("invalid-configuration", "declared tap module is unavailable")
        declared[kind] = names
    readable = set(declared["read"])
    result = {"read": declared["read"], "write": [name for name in declared["write"] if name in readable]}
    if "outputs" in taps:
        outputs = taps["outputs"]
        if not isinstance(outputs, dict) or len(outputs) > 256:
            raise WorkerError("invalid-configuration", "invalid declared tap output selectors")
        selected = {}
        for name, path in outputs.items():
            if not isinstance(name, str) or name not in readable:
                raise WorkerError("invalid-configuration", "output selector names an unavailable read tap")
            selected[name] = _declared_output_path(path, "tap")
        result["outputs"] = selected
    if "invocations" in taps:
        invocations = taps["invocations"]
        if not isinstance(invocations, dict) or len(invocations) > 256:
            raise WorkerError("invalid-configuration", "invalid declared tap invocation selectors")
        for name, index in invocations.items():
            if not isinstance(name, str) or name not in readable:
                raise WorkerError("invalid-configuration", "invocation selector names an unavailable read tap")
            if type(index) is not int or not 0 <= index <= 2**31:
                raise WorkerError("invalid-configuration", "invalid tap invocation index")
        result["invocations"] = dict(invocations)
    return result


def _is_model_output(value):
    # Import lazily: synthetic mode has no Transformers dependency. ModelOutput
    # has both mapping and attribute views that must remain synchronized.
    try:
        from transformers.utils import ModelOutput
    except ImportError:
        return False
    return isinstance(value, ModelOutput)


def _select_tap_output(output, path, *, writable, kind="tap"):
    """Follow literal container keys/indices, returning a leaf and its ancestors."""
    if path is None:
        # Preserve the original adapter's tensor / first sequence item contract.
        path = [0] if isinstance(output, (tuple, list)) else []
    value = output
    parents = []
    for component in path:
        if isinstance(component, str):
            if not isinstance(value, Mapping):
                raise WorkerError("worker-error", f"{kind} output key requires a mapping")
            if writable and type(value) is not dict and not _is_model_output(value):
                raise WorkerError("worker-error", "write tap returned an unsupported mapping type")
            if component not in value:
                raise WorkerError("worker-error", f"{kind} output key is unavailable")
        else:
            if not isinstance(value, (tuple, list)):
                raise WorkerError("worker-error", f"{kind} output index requires a sequence")
            if writable and type(value) not in (tuple, list):
                raise WorkerError("worker-error", "write tap returned an unsupported sequence type")
            if component >= len(value):
                raise WorkerError("worker-error", f"{kind} output index is unavailable")
        parents.append((value, component))
        value = value[component]
    return value, parents


def _replace_tap_output(parents, replacement):
    """Copy only selected ancestors, keeping all unselected values by identity."""
    for container, component in reversed(parents):
        if type(container) is tuple:
            values = list(container)
            values[component] = replacement
            replacement = tuple(values)
        else:
            # Plain dict/list and ModelOutput are validated before editing.
            # ModelOutput.__setitem__ updates its copied attribute view as well.
            cloned = copy(container)
            if cloned is container or type(cloned) is not type(container):
                raise WorkerError("worker-error", "write tap output cannot be copied faithfully")
            cloned[component] = replacement
            replacement = cloned
    return replacement


def _bind_activation_edit(edit, capabilities):
    """Bind an explicit tensor interpretation without changing legacy identities."""
    outputs = capabilities.get("outputs", {})
    invocations = capabilities.get("invocations", {})
    selection = {}
    if edit["tap"] in outputs:
        selection["output_path"] = list(outputs[edit["tap"]])
    if edit["tap"] in invocations:
        selection["invocation"] = invocations[edit["tap"]]
    if not selection:
        return edit
    binding = {
        "schema": "frob.wm.edit-binding/1",
        "base_edit_blake3": edit["blake3"],
        **selection,
    }
    payload = json.dumps(binding, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return {**edit, **selection, "blake3": _blake3_module().hash_hex(payload)}


def _apply_activation_edit(tensor, edit):
    """Evaluate h - alpha ((h-anchor) V) U^T in CPU f64 with bounded intermediates."""
    import numpy as np
    import torch

    if not torch.is_tensor(tensor) or not tensor.is_floating_point() or not 1 <= tensor.ndim <= 6:
        raise WorkerError("invalid-edit", "write tap must produce a floating activation")
    u, v, anchor, alpha = edit["u"], edit["v"], edit["anchor"], edit["alpha"]
    shape = tuple(tensor.shape)
    d, k = u.shape
    if shape[-1] != d or (anchor.shape != (d,) and anchor.shape != shape):
        raise WorkerError("invalid-edit", "edit dimensions do not match the activation")
    elements = tensor.numel()
    if elements * 8 > MAX_ARRAY_BYTES or (elements // d) * k * 8 > MAX_ARRAY_BYTES:
        raise WorkerError("invalid-edit", "edit intermediate exceeds byte limit")
    if not torch.isfinite(tensor).all().item():
        raise WorkerError("invalid-edit", "write tap contains non-finite values")
    # A validated zero edit preserves the exact tensor, dtype, device and signed
    # zeros. It also avoids 0 * overflow changing a mathematically zero update.
    if alpha == 0 or not np.any(u) or not np.any(v):
        return tensor
    base = tensor.detach().to("cpu", dtype=torch.float64).numpy()
    try:
        with np.errstate(over="raise", invalid="raise", divide="raise"):
            delta = (base - anchor) @ v
            if not np.isfinite(delta).all():
                raise FloatingPointError
            updated = base - alpha * (delta @ u.T)
            if not np.isfinite(updated).all():
                raise FloatingPointError
    except FloatingPointError:
        raise WorkerError("invalid-edit", "edit produced non-finite values") from None
    result = torch.from_numpy(np.ascontiguousarray(updated)).to(device=tensor.device, dtype=tensor.dtype)
    if not torch.isfinite(result).all().item():
        raise WorkerError("invalid-edit", "edit overflows the activation dtype")
    return result


def run_nexar_hf(
    req: dict, model_dir: str, device: str, *,
    model=None, output_names=None, output_quota=None, frames=None, edit=None,
    heads=None, head_output_names=None,
) -> dict:
    # Imported lazily so --mode synthetic needs zero external packages.
    import numpy as np
    import torch
    from transformers import AutoModel

    seed = _u64(req.get("seed", 0))
    _seed_nexar(seed)

    if frames is None:
        with open(req["frames_npy"], "rb") as handle:
            frames = _read_npy_bytes(handle.read(MAX_ARRAY_BYTES + 1))
    out_dir = req["out_dir"]
    tap_layers = req.get("tap_layers", [])
    os.makedirs(out_dir, exist_ok=True)

    if model is None:
        model = AutoModel.from_pretrained(model_dir, trust_remote_code=True, local_files_only=True)
        model.eval().to(device)

    frames = _prepare_model_input(frames, model)
    # The one-shot Rust launcher needs exactly two scalars. Resolve their
    # release names without writing the persistent protocol's head sidecars.
    declarations = _declared_heads(model) if heads is None and output_names is None else heads
    aliases = _scalar_aliases(declarations or [])
    if heads is None and declarations and len(aliases) != 2:
        raise WorkerError("invalid-configuration", "one-shot inference requires unique scalar speed and risk heads")

    head_bytes = sum(math.prod(head["output_shape"]) * 8 for head in heads) if heads is not None else 0
    capture_limit = output_quota if output_quota is not None else DEFAULT_OUTPUT_QUOTA_BYTES
    if head_bytes > capture_limit:
        raise WorkerError("output-quota-exceeded", "declared heads exceed output quota")
    capture_limit -= head_bytes
    captured = {}
    hooks = []
    if len(tap_layers) != len(set(tap_layers)):
        raise WorkerError("invalid-request", "duplicate requested tap layer")
    named = dict(model.named_modules())
    capabilities = _tap_capabilities(model.config.to_dict(), named)
    selected_invocations = capabilities.get("invocations", {})
    invocation_counts = {}
    edit_fired = False
    captured_bytes = 0
    hook_layers = list(tap_layers)
    if edit is not None:
        if edit["tap"] not in capabilities["write"]:
            raise WorkerError("unsupported-edit", "tap is not declared readable and writable")
        if edit["tap"] not in hook_layers:
            hook_layers.append(edit["tap"])
    readable = set(capabilities["read"])
    if any(layer not in readable for layer in tap_layers):
        raise WorkerError("worker-error", "requested tap layer is unavailable")
    try:
        for layer in hook_layers:
            def _make_hook(lname: str):
                def _hook(_mod, _inp, out):
                    nonlocal edit_fired, captured_bytes
                    invocation = invocation_counts.get(lname, 0)
                    invocation_counts[lname] = invocation + 1
                    if lname in selected_invocations and invocation != selected_invocations[lname]:
                        # A shared layer may return different shapes/containers
                        # on its other calls. Only the selected call is a tap.
                        return None
                    writable = edit is not None and lname == edit["tap"]
                    tensor, parents = _select_tap_output(
                        out, capabilities.get("outputs", {}).get(lname), writable=writable,
                    )
                    if not torch.is_tensor(tensor):
                        raise WorkerError("worker-error", "selected tap output is not a tensor")
                    replacement = None
                    if writable:
                        original_tensor = tensor
                        tensor = _apply_activation_edit(tensor, edit)
                        edit_fired = True
                        if tensor is original_tensor:
                            replacement = out
                        else:
                            replacement = _replace_tap_output(parents, tensor)
                    if lname in tap_layers:
                        if tensor.numel() * 8 > MAX_ARRAY_BYTES:
                            raise WorkerError("output-quota-exceeded", "tap array exceeds byte limit")
                        previous_bytes = captured[lname].nbytes if lname in captured else 0
                        next_bytes = captured_bytes - previous_bytes + tensor.numel() * 8
                        if next_bytes > capture_limit:
                            raise WorkerError("output-quota-exceeded", "tap captures exceed quota")
                        captured[lname] = tensor.detach().to("cpu", dtype=torch.float64).clone().numpy()
                        captured_bytes = next_bytes
                    return replacement
                return _hook

            hooks.append(named[layer].register_forward_hook(_make_hook(layer)))

        # Constructors may consume RNG state. The forward seed is independent
        # of the initialization seed and of earlier requests in this process.
        _seed_nexar(seed)
        x = torch.from_numpy(frames).to(device)
        with torch.no_grad():
            outputs = model(x)
    finally:
        for h in hooks:
            h.remove()

    if edit is not None and not edit_fired:
        if edit["tap"] in selected_invocations:
            raise WorkerError("worker-error", "selected write tap invocation did not occur")
        raise WorkerError("worker-error", "write tap produced no activation")
    for layer in tap_layers:
        if layer not in captured:
            if layer in selected_invocations:
                raise WorkerError("worker-error", "selected read tap invocation did not occur")
            raise WorkerError("worker-error", "requested tap layer produced no activation")
    result = {
        "schema": SCHEMA, "model_mode": "nexar-hf", "authorization": authorization(),
    }
    if heads is None:
        if declarations:
            scalars = {
                aliases[head["name"]]: _head_array(outputs, head).item()
                for head in declarations if head["name"] in aliases
            }
        else:
            scalars = {name: _nexar_scalar(outputs, name) for name in ("speed_mps", "collision_risk")}
        speed_mps, collision_risk = _validate_nexar_outputs(
            tap_layers, captured, scalars["speed_mps"], scalars["collision_risk"],
        )
        result.update(speed_mps=speed_mps, collision_risk=collision_risk)
    else:
        result["heads"] = {}

    pending = []
    total_bytes = 0

    def enqueue(safe_name, arr):
        nonlocal total_bytes
        if arr.nbytes > MAX_ARRAY_BYTES:
            raise WorkerError("output-quota-exceeded", "output array exceeds byte limit")
        if not np.isfinite(arr).all():
            raise WorkerError("worker-error", "model produced non-finite output values")
        buffer = io.BytesIO()
        np.save(buffer, arr, allow_pickle=False)
        payload = buffer.getvalue()
        if len(payload) > MAX_ARRAY_BYTES:
            raise WorkerError("output-quota-exceeded", "serialized output exceeds byte limit")
        total_bytes += len(payload)
        if output_quota is not None and total_bytes > output_quota:
            raise WorkerError("output-quota-exceeded", "outputs exceed shared quota")
        pending.append((safe_name, payload))

    for layer in tap_layers:
        safe_name = output_names[layer] if output_names is not None else _safe_layer_filename(layer)
        enqueue(safe_name, np.ascontiguousarray(captured[layer], dtype=np.float64))
    if heads is not None:
        for head in heads:
            array = _head_array(outputs, head)
            enqueue(head_output_names[head["name"]], array)
            result["heads"][head["name"]] = {"kind": head["kind"], "shape": list(array.shape)}
            if head["name"] in aliases:
                result[aliases[head["name"]]] = float(array.item())
    for safe_name, payload in pending:
        with open(os.path.join(out_dir, safe_name), "xb" if output_names is not None else "wb") as handle:
            handle.write(payload)

    return result


def _validate_nexar_outputs(tap_layers, captured: dict, speed_mps: float, collision_risk: float):
    """Verify every requested tap fired and scalar outputs are finite before writing files."""
    for layer in tap_layers:
        if layer not in captured:
            raise WorkerError("worker-error", "requested tap layer produced no activation")
    if not (math.isfinite(speed_mps) and math.isfinite(collision_risk)):
        raise WorkerError("worker-error", "model produced non-finite scalar output")
    return speed_mps, collision_risk


class WorkerSession:
    """One launcher-selected backend, retained across bounded inference jobs."""

    def __init__(self, mode: str, model_dir: str, device: str, latent_dim: int, scratch_dir: str):
        self.mode = mode
        self.model_dir = model_dir
        self.device = device
        self.latent_dim = latent_dim
        self.scratch_dir = Path(scratch_dir).resolve()
        self._model = None
        self._model_key = None

    def close(self) -> None:
        had_model = self._model is not None
        self._model = None
        self._model_key = None
        if had_model:
            gc.collect()

    def _load_model(self, init: str = "pretrained", init_seed: int = 0):
        if init not in ("pretrained", "random"):
            raise WorkerError("invalid-request", "invalid initialization mode")
        init_seed = _u64(init_seed)
        key = (init, init_seed if init == "random" else None)
        if self._model is not None and self._model_key == key:
            return self._model
        if not self.model_dir:
            raise WorkerError("invalid-configuration", "live mode requires a local model directory")
        from transformers import AutoConfig, AutoModel

        if init == "random" and not callable(getattr(AutoModel, "from_config", None)):
            raise WorkerError("unsupported-init", "random initialization is unavailable for this backend")
        # At most one model is retained: release the old weights before any
        # constructor runs. A failed construction leaves an empty, usable session.
        self.close()
        _seed_nexar(init_seed if init == "random" else 0)
        if init == "random":
            config = AutoConfig.from_pretrained(
                self.model_dir, trust_remote_code=True, local_files_only=True,
            )
            _seed_nexar(init_seed)
            model = AutoModel.from_config(config, trust_remote_code=True)
        else:
            model = AutoModel.from_pretrained(
                self.model_dir, trust_remote_code=True, local_files_only=True,
            )
        self._model = model.eval().to(self.device)
        self._model_key = key
        return self._model

    def describe(self) -> dict:
        if self.mode == "synthetic":
            return {
                "input": {"dtype": "<f8", "rank": 2},
                "heads": [
                    {"name": "speed_mps", "kind": "speed", "output_shape": []},
                    {"name": "collision_risk", "kind": "collision-risk", "output_shape": []},
                ],
                "taps": {"read": [], "write": [], "arbitrary_read_names": True},
                "latent_dim": self.latent_dim,
                "supports_random_init": False,
            }
        from transformers import AutoModel

        model = self._model if self._model is not None else self._load_model()
        configuration = model.config.to_dict()
        input_spec = _declared_input(model)
        heads = _declared_heads(model)
        # These are release facts only when the checkpoint supplies them. Empty
        # entries let the launcher reject an incomplete handshake, not guess it.
        return {
            "input": input_spec if input_spec is not None else {},
            "heads": heads if heads is not None else [],
            "taps": _tap_capabilities(configuration, dict(model.named_modules())),
            "supports_random_init": callable(getattr(AutoModel, "from_config", None)),
        }

    def _scratch_file(self, name: str, *, capture: bool = False):
        path = self.scratch_dir / _name(name)
        flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
        try:
            # Do not follow a scratch symlink, or block opening a FIFO/device.
            if path.is_symlink():
                raise WorkerError("invalid-input", "array must be a regular scratch file")
            fd = os.open(path, flags)
        except OSError:
            raise WorkerError("invalid-input", "array is unavailable in scratch") from None
        with os.fdopen(fd, "rb") as handle:
            info = os.fstat(handle.fileno())
            if not stat.S_ISREG(info.st_mode) or info.st_size > MAX_ARRAY_BYTES:
                raise WorkerError("invalid-input", "array exceeds file bounds")
            blake3 = _blake3_module().Blake3Hasher()
            synthetic = hashlib.blake2b(digest_size=32)
            count = 0
            retained = bytearray() if capture else None
            while chunk := handle.read(1024 * 1024):
                count += len(chunk)
                if count > MAX_ARRAY_BYTES:
                    raise WorkerError("invalid-input", "array exceeds file bounds")
                blake3.update(chunk)
                synthetic.update(chunk)
                if retained is not None:
                    retained.extend(chunk)
        payload = bytes(retained) if retained is not None else None
        return blake3.finalize().hex(), synthetic.digest(), count, payload

    def _file_digests(self, name: str):
        return self._scratch_file(name)[:3]

    def _verified_input(self, descriptor, *, capture: bool = True):
        if not isinstance(descriptor, dict) or set(descriptor) != {"name", "blake3"}:
            raise WorkerError("invalid-request", "input requires a name and BLAKE3 digest")
        name, expected = _name(descriptor["name"]), descriptor["blake3"]
        if not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected):
            raise WorkerError("invalid-request", "invalid input digest")
        actual, synthetic, _, payload = self._scratch_file(name, capture=capture)
        if actual != expected:
            raise WorkerError("input-digest-mismatch", "input digest does not match")
        return payload, synthetic, actual

    def _load_edit(self, params: dict) -> dict:
        import numpy as np

        tap, alpha, descriptors = params.get("tap"), params.get("alpha"), params.get("edit")
        if not isinstance(tap, str) or not tap or len(tap) > 128:
            raise WorkerError("invalid-request", "invalid write tap name")
        try:
            _name(_safe_layer_filename(tap))
        except ValueError:
            raise WorkerError("invalid-request", "invalid write tap name") from None
        if type(alpha) not in (int, float) or not 0 <= alpha <= 1:
            raise WorkerError("invalid-request", "edit alpha must be finite and within zero and one")
        alpha = float(alpha)
        if not isinstance(descriptors, dict) or set(descriptors) != {"u", "v", "anchor"}:
            raise WorkerError("invalid-request", "edit requires u, v and anchor inputs")
        result = {"tap": tap, "alpha": alpha}
        identity = {
            "schema": "frob.wm.edit/1", "tap": tap,
            "alpha_f64_le": struct.pack("<d", alpha).hex(),
        }
        for role in ("u", "v", "anchor"):
            payload, _, digest = self._verified_input(descriptors[role])
            array = _read_npy_bytes(payload)
            if array.size * 8 > MAX_ARRAY_BYTES:
                raise WorkerError("invalid-edit", "edit array exceeds f64 byte limit")
            result[role] = np.asarray(array, dtype=np.float64)
            identity[role] = digest
        u, v, anchor = result["u"], result["v"], result["anchor"]
        if u.ndim != 2 or v.ndim != 2 or u.shape != v.shape or any(d == 0 for d in u.shape):
            raise WorkerError("invalid-edit", "edit factors must have the same nonempty matrix shape")
        if not 1 <= anchor.ndim <= 6 or anchor.shape[-1] != u.shape[0] or not anchor.size:
            raise WorkerError("invalid-edit", "edit anchor has an incompatible shape")
        encoded = json.dumps(identity, sort_keys=True, separators=(",", ":")).encode("utf-8")
        result["blake3"] = _blake3_module().hash_hex(encoded)
        return result

    def handle(self, request: dict) -> dict:
        allowed = {"schema", "job", "job_id", "inputs", "params", "output_quota_bytes"}
        if set(request) - allowed:
            raise WorkerError("invalid-request", "unknown job field")
        job = request.get("job")
        if job not in ("describe", "infer", "infer-edit", "shutdown"):
            raise WorkerError("unsupported-job", "job kind is not supported")
        job_id = _name(request.get("job_id"), limit=64)
        inputs = request.get("inputs", [])
        params = request.get("params", {})
        if not isinstance(inputs, list) or not isinstance(params, dict):
            raise WorkerError("invalid-request", "invalid inputs or parameters")
        quota = request.get("output_quota_bytes", DEFAULT_OUTPUT_QUOTA_BYTES)
        if type(quota) is not int or not 0 <= quota <= MAX_OUTPUT_QUOTA_BYTES:
            raise WorkerError("invalid-request", "invalid output quota")
        response = {
            "schema": SCHEMA, "job": job, "job_id": job_id, "status": "ok",
            "model_mode": self.mode, "authorization": authorization(), "outputs": [],
        }
        if job not in ("infer", "infer-edit"):
            if inputs or params:
                raise WorkerError("invalid-request", "this job accepts no inputs or parameters")
            if job == "describe":
                with redirect_stdout(sys.stderr):
                    response["description"] = self.describe()
            else:
                self.close()
            return response

        allowed_params = {"seed", "tap_layers", "init", "init_seed"}
        if job == "infer-edit":
            if self.mode == "synthetic":
                raise WorkerError("unsupported-job", "synthetic backend has no writable taps")
            allowed_params.update(("tap", "alpha", "edit"))
        if set(params) - allowed_params:
            raise WorkerError("invalid-request", "unknown inference parameter")
        seed = _u64(params.get("seed", 0))
        init_seed = _u64(params.get("init_seed", 0))
        init = params.get("init", "pretrained")
        if init not in ("pretrained", "random"):
            raise WorkerError("invalid-request", "invalid initialization mode")
        if init == "random" and self.mode == "synthetic":
            raise WorkerError("unsupported-init", "random initialization is unavailable for this backend")
        layers = params.get("tap_layers", [])
        if not isinstance(layers, list) or len(layers) > 256:
            raise WorkerError("invalid-request", "invalid tap list")
        output_names = {}
        for layer in layers:
            if not isinstance(layer, str) or len(layer) > 128:
                raise WorkerError("invalid-request", "invalid tap name")
            try:
                leaf = _safe_layer_filename(layer)
            except ValueError:
                raise WorkerError("invalid-request", "invalid tap name") from None
            name = _name(f"{job_id}.{leaf}")
            output_names[layer] = name
        if len(inputs) != 1:
            raise WorkerError("invalid-request", "infer requires one named input with its BLAKE3 digest")
        frames_bytes, synthetic_digest, _ = self._verified_input(
            inputs[0], capture=self.mode != "synthetic",
        )
        input_name = inputs[0]["name"]
        frames = _read_npy_bytes(frames_bytes) if frames_bytes is not None else None
        edit = self._load_edit(params) if job == "infer-edit" else None
        legacy_request = {
            "frames_npy": str(self.scratch_dir / input_name),
            "out_dir": str(self.scratch_dir), "seed": seed, "tap_layers": layers,
        }
        model, heads, head_output_names = None, None, {}
        if self.mode != "synthetic":
            with redirect_stdout(sys.stderr):
                model = self._load_model(init, init_seed)
                heads = _declared_heads(model)
                if edit is not None:
                    capabilities = _tap_capabilities(model.config.to_dict(), dict(model.named_modules()))
                    edit = _bind_activation_edit(edit, capabilities)
            if heads is not None:
                for head in heads:
                    head_output_names[head["name"]] = _name(f"{job_id}.head.{head['name']}.npy")
        # A single namespace covers both old tap names and new head files.
        # Case-folding also makes the request safe on case-insensitive scratch.
        all_output_names = [output_names[layer] for layer in layers] + list(head_output_names.values())
        folded_names = set()
        for name in all_output_names:
            if name.casefold() in folded_names:
                raise WorkerError("invalid-request", "output names collide")
            folded_names.add(name.casefold())
            if os.path.lexists(self.scratch_dir / name):
                raise WorkerError("output-exists", "an output file already exists")
        if self.mode == "synthetic":
            array_bytes = len(_npy_f64_header((1, self.latent_dim))) + 8 * self.latent_dim
            if array_bytes > MAX_ARRAY_BYTES or array_bytes * len(layers) > quota:
                raise WorkerError("output-quota-exceeded", "tap outputs exceed quota")
            result = run_synthetic(
                legacy_request, self.latent_dim,
                frames_digest=synthetic_digest, output_names=output_names,
            )
        else:
            with redirect_stdout(sys.stderr):
                result = run_nexar_hf(
                    legacy_request, self.model_dir, self.device,
                    model=model, output_names=output_names, output_quota=quota,
                    frames=frames, edit=edit, heads=heads, head_output_names=head_output_names,
                )
        response.update(result)
        if edit is not None:
            response["edit"] = {key: edit[key] for key in ("tap", "alpha", "blake3")}
            for selector in ("output_path", "invocation"):
                if selector in edit:
                    response["edit"][selector] = edit[selector]
        response["initialization"] = {"mode": init}
        if init == "random":
            response["initialization"]["seed"] = str(init_seed)
        total = 0
        head_by_output = {filename: name for name, filename in head_output_names.items()}
        for name in all_output_names:
            digest, _, size = self._file_digests(name)
            total += size
            if total > quota:
                raise WorkerError("output-quota-exceeded", "outputs exceed shared quota")
            descriptor = {"name": name, "bytes": size, "blake3": digest}
            response["outputs"].append(descriptor)
            if name in head_by_output:
                response["heads"][head_by_output[name]]["output"] = descriptor
        return response


def _error_response(request, error: WorkerError) -> dict:
    request = request if isinstance(request, dict) else {}
    job = request.get("job")
    job_id = request.get("job_id")
    if not isinstance(job_id, str) or not _NAME.fullmatch(job_id) or ".." in job_id:
        job_id = ""
    return {
        "schema": SCHEMA, "job": job if job in ("describe", "infer", "infer-edit", "shutdown") else "",
        "job_id": job_id, "status": error.status,
        "error": {"code": "FROB-REF-513", "message": str(error)},
        "authorization": authorization(), "outputs": [],
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="FrankenRobotics Track-A World Model IPC Worker")
    parser.add_argument("--mode", choices=["synthetic", "nexar-hf"], default="synthetic")
    parser.add_argument("--model-dir", default="", help="Local checkpoint directory under BIG_SCRATCH")
    parser.add_argument("--device", default="cpu", help="Torch device for nexar-hf mode (cpu|mps|cuda)")
    parser.add_argument("--latent-dim", type=int, default=16)
    parser.add_argument("--serve", action="store_true", help="Serve framed describe/infer/infer-edit/shutdown jobs until shutdown or EOF")
    parser.add_argument("--scratch-dir", default=".", help="Launcher-selected scratch directory for --serve jobs")
    args = parser.parse_args()
    if not 0 < args.latent_dim <= MAX_ARRAY_BYTES // 8:
        parser.error("--latent-dim must be positive and fit within the array limit")
    if args.mode == "nexar-hf" and not args.model_dir:
        parser.error("--model-dir is required for --mode nexar-hf")
    if args.serve and not Path(args.scratch_dir).is_dir():
        parser.error("--scratch-dir must be an existing directory")

    worker = WorkerSession(args.mode, args.model_dir, args.device, args.latent_dim, args.scratch_dir)
    reader, writer = sys.stdin.buffer, sys.stdout.buffer
    cap = MAX_JOB_FRAME_BYTES if args.serve else MAX_IPC_FRAME_BYTES
    try:
        while True:
            try:
                payload = _read_frame(reader, cap=cap, allow_eof=args.serve)
            except WorkerError as error:
                sys.stderr.write(f"{SCHEMA}: {error}\n")
                return 2
            if payload is None:
                return 0
            request = None
            try:
                request = _decode_request(payload)
                if args.serve or "job" in request:
                    if len(payload) > MAX_JOB_FRAME_BYTES:
                        raise WorkerError("invalid-request", "job payload exceeds frame bounds")
                    response = worker.handle(request)
                else:
                    # The current Rust launcher closes neither stdin nor the child
                    # until after its one response. Do not wait for another frame.
                    _u64(request.get("seed", 0))
                    with redirect_stdout(sys.stderr):
                        if args.mode == "synthetic":
                            response = run_synthetic(request, args.latent_dim)
                        else:
                            response = run_nexar_hf(request, args.model_dir, args.device)
                _write_frame(writer, response, cap=cap)
            except (BrokenPipeError, EOFError):
                return 2
            except Exception as error:
                if not isinstance(error, WorkerError):
                    error = WorkerError("worker-error", "worker could not complete the request")
                if not args.serve:
                    sys.stderr.write(f"{SCHEMA}: {error}\n")
                    return 2
                try:
                    _write_frame(writer, _error_response(request, error), cap=cap)
                except (BrokenPipeError, OSError, WorkerError):
                    return 2
                continue
            if not args.serve or request.get("job") == "shutdown":
                return 0
    finally:
        worker.close()


if __name__ == "__main__":
    raise SystemExit(main())

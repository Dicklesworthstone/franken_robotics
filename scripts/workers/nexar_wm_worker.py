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
paths. Synthetic mode hashes with the checked-in, pure-stdlib BLAKE3 implementation.
Live jobs can accelerate the same digest with the optional in-process blake3 package.
BADAS3 accepts an optional sensor_speed_mps at the final exposure of a video window.
Its response names the speed source and includes all native trajectory_controls,
ordered [longitudinal acceleration in m/s², curvature in 1/m] at trajectory_dt_s.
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
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    import numpy as np

MAX_IPC_FRAME_BYTES = 16 * 1024 * 1024
MAX_JOB_FRAME_BYTES = 1024 * 1024
MAX_ARRAY_BYTES = 256 * 1024 * 1024
MAX_NPY_HEADER_BYTES = 64 * 1024
MAX_DECLARED_HEADS = 256
MAX_TAP_OUTPUT_DEPTH = 16
MAX_FLOAT32 = float.fromhex("0x1.fffffep127")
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


def _file_blake3(mode):
    if mode == "nexar-hf":
        try:
            from blake3 import blake3
        except ImportError:
            pass
        else:
            native = blake3(max_threads=1)
            return native.update, native.digest
    reference = _blake3_module().Blake3Hasher()
    return reference.update, reference.finalize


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


def _sensor_speed_mps(request: dict):
    if "sensor_speed_mps" not in request:
        return None
    value = request["sensor_speed_mps"]
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not 0 <= value <= MAX_FLOAT32:
        raise WorkerError("invalid-request", "sensor_speed_mps must be a finite nonnegative float32 speed")
    return float(value)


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
    if "sensor_speed_mps" in req:
        raise WorkerError("invalid-request", "sensor_speed_mps requires BADAS3")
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
        "device": "cpu",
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
    if not torch.are_deterministic_algorithms_enabled() or torch.is_deterministic_algorithms_warn_only_enabled():
        torch.use_deterministic_algorithms(True)


def _is_badas3_dir(model_dir: str) -> bool:
    if not model_dir:
        return False
    cfg_path = Path(model_dir) / "config.json"
    if not cfg_path.is_file() or cfg_path.is_symlink():
        return False
    try:
        data = json.loads(cfg_path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError):
        return False
    return isinstance(data, dict) and data.get("model_type") == "badas3"


def _is_badas3_model(model) -> bool:
    cfg = getattr(model, "config", None)
    return getattr(cfg, "model_type", None) == "badas3"


def _resolve_device(device: str) -> str:
    if device != "auto":
        return device
    import torch

    if torch.cuda.is_available():
        return "cuda"
    mps = getattr(torch.backends, "mps", None)
    if mps is not None and mps.is_available():
        return "mps"
    return "cpu"


def _model_device(model, fallback: str) -> str:
    """Report where the loaded model lives, including a selected CUDA ordinal."""
    for name in ("parameters", "buffers"):
        tensors = getattr(model, name, None)
        if tensors is not None:
            first = next(iter(tensors()), None)
            if first is not None:
                return str(first.device)
    return _resolve_device(fallback)


def _disable_hf_progress_bars() -> None:
    os.environ.setdefault("HF_HUB_OFFLINE", "1")
    os.environ.setdefault("TRANSFORMERS_OFFLINE", "1")
    os.environ.setdefault("HF_HUB_DISABLE_PROGRESS_BARS", "1")
    os.environ.setdefault("TQDM_DISABLE", "1")
    try:
        from transformers.utils import logging as hf_logging

        hf_logging.disable_progress_bar()
    except Exception:
        pass


def _badas3_tap_names(model) -> list[str]:
    named = dict(model.named_modules())
    backbone = getattr(model.config, "backbone", None) or {}
    n_layers = int(backbone.get("num_hidden_layers", 40))
    taps = [f"encoder.layer.{i}" for i in range(n_layers) if f"encoder.layer.{i}" in named]
    if "pool" in named:
        taps.append("pool")
    return taps


def _finite_float(val, msg: str) -> float:
    if isinstance(val, bool) or not isinstance(val, (int, float)):
        raise WorkerError("invalid-request", msg)
    try:
        out = float(val)
    except OverflowError:
        raise WorkerError("invalid-request", msg) from None
    if not math.isfinite(out):
        raise WorkerError("invalid-request", msg)
    return out


def _describe_badas3(model) -> dict:
    cfg = model.config
    taps = {**_model_tap_capabilities(model), "token_layout": "t h w"}
    pose_cfg = getattr(cfg, "pose", None) or {}
    traj_cfg = getattr(cfg, "trajectory", None) or {}
    pose_steps = int(pose_cfg.get("steps", 19))
    traj_modes = int(traj_cfg.get("num_modes", 6))
    traj_steps = int(traj_cfg.get("horizon_steps", 64))
    dt = float(getattr(cfg, "dt", 0.1))
    fps = float(getattr(cfg, "fps", 8.0))
    fps_num = int(round(fps))
    frame_conv = str(getattr(cfg, "frame", "forward_left"))
    return {
        "model_type": "badas3",
        "head_sidecars": True,
        "input": {
            "num_frames": int(cfg.num_frames),
            "fps_num": fps_num,
            "fps_den": 1,
            "frame_stride": 1,
            "width": int(cfg.image_size),
            "height": int(cfg.image_size),
            "resize": str(getattr(cfg, "resize_mode", "squash_area")),
            "dtype": "<f4",
            "rank": 5,
        },
        "heads": [
            {
                "name": "speed_mps",
                "kind": "speed",
                "output_shape": [1],
                "unit": "m/s",
                "frame": "ego",
                "horizon_s": 0.0,
                "dt_s": 0.0,
            },
            {
                "name": "risk_prob",
                "kind": "collision-risk",
                "output_shape": [1],
                "unit": "1",
                "frame": "ego",
                "horizon_s": 0.0,
                "dt_s": 0.0,
            },
            {
                "name": "pose_xy",
                "kind": "ego-path",
                "output_shape": [pose_steps + 1, 2],
                "unit": "m",
                "frame": frame_conv,
                "horizon_s": round(pose_steps * dt, 6),
                "dt_s": dt,
            },
            {
                "name": "trajectory_xy",
                "kind": "trajectories",
                "output_shape": [traj_modes, traj_steps, 2],
                "unit": "m",
                "frame": frame_conv,
                "horizon_s": round(traj_steps * dt, 6),
                "dt_s": dt,
            },
        ],
        "decoder": {"has_video_decoder": False},
        "taps": taps,
        "latent_dim": int(cfg.feature_dim),
        "supports_random_init": True,
    }


def _badas3_window(frames, num_frames, height, width):
    """Validate one BADAS3 window and return (is_rgb, pixels_or_model_tensor)."""
    import numpy as np

    if (
        any(type(size) is not int or size <= 0 for size in (num_frames, height, width))
        or 3 * num_frames * height * width > MAX_ARRAY_BYTES // 4
    ):
        raise WorkerError("invalid-configuration", "invalid BADAS3 input dimensions")
    if frames.dtype.kind not in "iuf" or not frames.size or frames.nbytes > MAX_ARRAY_BYTES:
        raise WorkerError("invalid-input", "BADAS3 requires a bounded numeric frame window")
    if frames.dtype.kind == "f" and not np.isfinite(frames).all():
        raise WorkerError("invalid-input", "input frame array contains non-finite values")
    if frames.ndim == 4 and frames.shape[-1] == 3:
        if frames.shape[0] != num_frames:
            raise WorkerError("invalid-input", "frame window length does not match model config")
        if frames.shape[1] <= 0 or frames.shape[2] <= 0:
            raise WorkerError("invalid-input", "frame spatial dimensions must be positive")
        low, high = frames.min(), frames.max()
        if low < 0 or high > 255:
            raise WorkerError("invalid-input", "RGB frame values must be in [0, 255]")
        if frames.dtype.kind == "f":
            if high <= 1:
                return True, frames
            if not np.all(frames == np.floor(frames)):
                raise WorkerError("invalid-input", "float RGB frames above 1.0 must be exact integer 0..255 pixels")
        return True, np.ascontiguousarray(frames, dtype=np.uint8)

    model_shape = (1, 3, num_frames, height, width)
    if frames.shape == model_shape:
        values = frames
    elif frames.shape == model_shape[1:]:
        values = frames[None, ...]
    elif frames.shape == (1, num_frames, 3, height, width):
        values = frames.transpose(0, 2, 1, 3, 4)
    else:
        raise WorkerError("invalid-input", "input array shape does not match BADAS3 input contract")
    try:
        with np.errstate(over="raise", invalid="raise"):
            values = np.ascontiguousarray(values, dtype=np.float32)
    except (FloatingPointError, OverflowError):
        raise WorkerError("invalid-input", "preprocessed BADAS3 input exceeds float32 range") from None
    return False, values


def _prepare_badas3_tensor(frames, cfg, device: str):
    import torch

    is_rgb, values = _badas3_window(frames, int(cfg.num_frames), int(cfg.image_size), int(cfg.image_size))
    if is_rgb:
        from badas3 import BADAS3VideoProcessor

        proc = BADAS3VideoProcessor(config=cfg)
        try:
            tensor = proc(values, return_tensors="pt")["pixel_values_videos"]
        except ValueError as err:
            raise WorkerError("invalid-input", f"BADAS3 video preprocessing rejected frames: {err}") from None
    else:
        tensor = torch.from_numpy(values)
    if not torch.isfinite(tensor).all():
        raise WorkerError("invalid-input", "preprocessed BADAS3 input contains non-finite values")
    return tensor.to(device=device, dtype=torch.float32)


def _cpu_f64(tensor):
    # MPS cannot allocate doubles, including during a combined device/dtype copy.
    return tensor.detach().cpu().double()


def _extract_badas3_outputs(outputs, heads):
    """Use the same verified per-window predictions for inline JSON and optional NPY files."""
    import numpy as np

    arrays = {}
    for head in heads:
        name = head["name"]
        # Speed and risk are already (B,) = (1,). Paths and modes have a
        # leading batch axis beyond their declared per-window shape.
        if name in ("pose_xy", "trajectory_xy"):
            batched = {**head, "output_shape": [1, *head["output_shape"]]}
            arrays[name] = _head_array(outputs, batched)[0]
        else:
            arrays[name] = _head_array(outputs, head)
    pose_arr, traj_arr = arrays["pose_xy"], arrays["trajectory_xy"]
    controls = _head_array(outputs, {"name": "trajectory_controls", "output_shape": [1, *traj_arr.shape]})[0]
    speed_mps = float(arrays["speed_mps"].item())
    speed_head_mps = float(_head_array(outputs, {"name": "speed_head_mps", "output_shape": [1]}).item())
    risk_prob = float(arrays["risk_prob"].item())
    risk_logit = float(_head_array(outputs, {"name": "risk_logit", "output_shape": [1]}).item())
    logits_arr = _head_array(outputs, {"name": "trajectory_logits", "output_shape": [1, traj_arr.shape[0]]})[0]
    shifted = logits_arr - float(np.max(logits_arr))
    exp_l = np.exp(shifted)
    probs_arr = exp_l / float(np.sum(exp_l))
    best_idx = int(np.argmax(logits_arr))
    return {
        "speed_mps": speed_mps,
        "speed_head_mps": speed_head_mps,
        "collision_risk": risk_prob,
        "risk_logit": risk_logit,
        "pose_xy": pose_arr.tolist(),
        "trajectory_xy": traj_arr.tolist(),
        "trajectory_controls": controls.tolist(),
        "trajectory_logits": logits_arr.tolist(),
        "trajectory_mode_probs": probs_arr.tolist(),
        "trajectory_best_mode": best_idx,
        "trajectory_best_xy": traj_arr[best_idx].tolist(),
        "heads": {
            head["name"]: {
                "kind": head["kind"], "shape": head["output_shape"],
                "values": arrays[head["name"]].ravel().tolist(),
            }
            for head in heads
        },
    }, arrays


def _rank1_edit_fn(edit: dict, direction_vec):
    """Validate a rank-1 direction edit and return the function that applies it to one tensor."""
    import torch

    mode = edit["mode"]
    scale = _finite_float(edit.get("scale", 1.0), "edit scale and bias must be finite")
    bias = _finite_float(edit.get("bias", 0.0), "edit scale and bias must be finite")
    try:
        u_base = torch.tensor(direction_vec, dtype=torch.float64).reshape(-1)
    except (TypeError, ValueError, OverflowError):
        raise WorkerError("invalid-request", "edit direction must be non-empty and finite") from None
    if u_base.numel() == 0 or not torch.isfinite(u_base).all().item():
        raise WorkerError("invalid-request", "edit direction must be non-empty and finite")
    if mode == "erase":
        norm = float(torch.linalg.vector_norm(u_base).item())
        if not math.isfinite(norm) or norm <= 1e-12:
            raise WorkerError("invalid-request", "erase edit direction must have non-zero norm")
        u_base = u_base / norm

    def _apply(tensor):
        if not torch.is_tensor(tensor) or not tensor.is_floating_point() or not 1 <= tensor.ndim <= 6:
            raise WorkerError("invalid-edit", "write tap must produce a floating activation")
        if tensor.shape[-1] != u_base.numel():
            raise WorkerError("invalid-request", "edit direction width does not match tap dimension")
        if not torch.isfinite(tensor).all().item():
            raise WorkerError("invalid-edit", "write tap contains non-finite values")
        orig_dtype = tensor.dtype
        # Preserve float64 precision for float64 taps while promoting float16/bfloat16
        # to float32 so CUDA/MPS autocast does not degrade dot-product erasure accuracy.
        work_dtype = torch.float64 if orig_dtype == torch.float64 else torch.float32
        t_work = tensor.to(dtype=work_dtype)
        u = u_base.to(device=tensor.device, dtype=work_dtype)
        view_shape = [1] * (t_work.ndim - 1) + [u.numel()]
        u_view = u.view(*view_shape)
        if mode == "add":
            out = t_work + (scale * u_view)
        elif mode == "erase":
            proj = (t_work * u_view).sum(dim=-1, keepdim=True)
            out = t_work - proj * u_view + (bias * u_view)
        elif mode == "affine":
            out = (scale * t_work) + (bias * u_view)
        else:
            raise WorkerError("invalid-request", "unsupported edit mode")
        if not torch.isfinite(out).all().item():
            raise WorkerError("invalid-edit", "edit produced non-finite values")
        result = out.to(dtype=orig_dtype)
        if not torch.isfinite(result).all().item():
            raise WorkerError("invalid-edit", "edit overflows the activation dtype")
        return result

    return _apply


def _make_edit_hook(edit: dict, direction_vec):
    _apply = _rank1_edit_fn(edit, direction_vec)

    def _hook(_mod, _inp, out):
        if isinstance(out, tuple):
            return (_apply(out[0]), *out[1:])
        if isinstance(out, list):
            return [_apply(out[0]), *out[1:]]
        return _apply(out)

    return _hook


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


def _load_numeric_npy(path) -> "np.ndarray":
    """Read a bounded numeric NPY v1/v2 array (int/uint/float) without pre-allocating from untrusted headers."""
    try:
        if isinstance(path, (bytes, bytearray, memoryview)):
            payload = bytes(path)
        elif hasattr(path, "read"):
            payload = path.read(MAX_ARRAY_BYTES + 1)
        else:
            with open(path, "rb") as handle:
                payload = handle.read(MAX_ARRAY_BYTES + 1)
    except OSError:
        raise WorkerError("invalid-input", "malformed or unsupported .npy input") from None
    if not isinstance(payload, bytes):
        raise WorkerError("invalid-input", "malformed or unsupported .npy input")
    return _read_npy_bytes(payload, allow_integer=True).copy()


def _read_npy_bytes(payload: bytes, *, allow_integer: bool = False):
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
    if type(header["fortran_order"]) is not bool:
        raise WorkerError("invalid-input", "unsupported NPY dtype or layout")
    if allow_integer:
        if not isinstance(dtype, str):
            raise WorkerError("invalid-input", "unsupported NPY dtype or layout")
        try:
            dt = np.dtype(dtype)
        except (TypeError, ValueError):
            raise WorkerError("invalid-input", "unsupported NPY dtype or layout") from None
        if dt.hasobject or dt.fields is not None or dt.kind not in ("i", "u", "f") or dt.itemsize not in (1, 2, 4, 8):
            raise WorkerError("invalid-input", "input .npy array must have numeric dtype")
        itemsize = dt.itemsize
    else:
        if dtype not in ("<f4", "<f8"):
            raise WorkerError("invalid-input", "unsupported NPY dtype or layout")
        dt = np.dtype(dtype)
        itemsize = 4 if dtype == "<f4" else 8
    if not isinstance(shape, tuple) or len(shape) > 6:
        raise WorkerError("invalid-input", "NPY rank exceeds bounds")
    elements = 1
    for dimension in shape:
        if type(dimension) is not int or not 0 <= dimension <= 2**31:
            raise WorkerError("invalid-input", "NPY dimension exceeds bounds")
        elements *= dimension
        if elements > MAX_ARRAY_BYTES // itemsize:
            raise WorkerError("invalid-input", "NPY shape exceeds byte limit")
    if allow_integer and elements == 0:
        raise WorkerError("invalid-input", "input .npy array cannot be empty")
    offset = prefix + header_size
    if offset + elements * itemsize != len(payload):
        raise WorkerError("invalid-input", "NPY data length does not match its shape")
    try:
        array = np.frombuffer(payload, dtype=dt, count=elements, offset=offset).reshape(
            shape, order="F" if header["fortran_order"] else "C",
        )
    except (ValueError, OverflowError):
        raise WorkerError("invalid-input", "NPY shape cannot be represented") from None
    if dt.kind == "f" and not np.isfinite(array).all():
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
        value = _cpu_f64(value).numpy()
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
    base = _cpu_f64(tensor).numpy()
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
    result = torch.from_numpy(np.ascontiguousarray(updated)).to(dtype=tensor.dtype).to(device=tensor.device)
    if not torch.isfinite(result).all().item():
        raise WorkerError("invalid-edit", "edit overflows the activation dtype")
    return result


def _model_tap_capabilities(model):
    """Declared tap capabilities, with BADAS 3.0's encoder layers and pool writable by default."""
    configuration = model.config.to_dict()
    if not isinstance(configuration, dict):
        raise WorkerError("invalid-configuration", "invalid model configuration")
    named = dict(model.named_modules())
    if _is_badas3_model(model) and "taps" not in configuration:
        taps = _badas3_tap_names(model)
        return {
            "read": list(taps),
            "write": list(taps),
            "invocations": {name: 0 for name in taps},
        }
    return _tap_capabilities(configuration, named)


def run_nexar_hf(
    req: dict, model_dir: str, device: str, *,
    model=None, output_names=None, output_quota=None, frames=None, edit=None,
    heads=None, head_output_names=None, pool_tokens: bool = False, edit_direction=None,
    scalars_only: bool = False,
) -> dict:
    """Run one checkpoint forward pass, capturing read taps and applying at most one write-tap edit.

    Two edit forms reach the same write-tap hook:
    - the authenticated low-rank edit (`u`, `v`, `anchor`, `alpha`): h - alpha ((h - anchor) V) U^T;
    - the rank-1 direction edit (`mode` add/erase/affine with `edit_direction`, `scale`, `bias`).
    BADAS 3.0 checkpoints take RGB video windows through their own processor and return their
    speed, risk, ego-path and trajectory heads inline; other checkpoints take their declared tensor.
    """
    # Imported lazily so --mode synthetic needs zero external packages.
    import numpy as np
    import torch

    seed = _u64(req.get("seed", 0))
    _seed_nexar(seed)
    resolved_device = _resolve_device(device)

    badas3_input = _is_badas3_model(model) if model is not None else _is_badas3_dir(model_dir)
    sensor_speed = _sensor_speed_mps(req)
    if sensor_speed is not None and not badas3_input:
        raise WorkerError("invalid-request", "sensor_speed_mps requires BADAS3")
    if frames is None:
        if badas3_input:
            # BADAS 3.0 accepts integer or float RGB pixels; its processor validates them.
            frames = _load_numeric_npy(req["frames_npy"])
        else:
            with open(req["frames_npy"], "rb") as handle:
                frames = _read_npy_bytes(handle.read(MAX_ARRAY_BYTES + 1))
    out_dir = req["out_dir"]
    tap_layers = req.get("tap_layers", [])
    os.makedirs(out_dir, exist_ok=True)

    if model is None:
        if _is_badas3_dir(model_dir):
            _disable_hf_progress_bars()
            from badas3 import BADAS3Model

            model = BADAS3Model.from_pretrained(model_dir, local_files_only=True)
        else:
            from transformers import AutoModel

            model = AutoModel.from_pretrained(model_dir, trust_remote_code=True, local_files_only=True)
        model.eval().to(resolved_device)

    is_badas3 = _is_badas3_model(model)
    model_device = _model_device(model, resolved_device)
    if not is_badas3:
        frames = _prepare_model_input(frames, model)
    # The gym and one-shot Rust launcher use the same declared scalar selectors.
    # An explicit scalar request cannot fall back to undeclared attributes.
    if is_badas3:
        declarations = heads if heads is not None else _describe_badas3(model)["heads"]
    else:
        declarations = _declared_heads(model) if heads is None and output_names is None else heads
    aliases = _scalar_aliases(declarations or [])
    if (scalars_only or (not is_badas3 and heads is None and declarations)) and len(aliases) != 2:
        raise WorkerError("invalid-configuration", "inline inference requires unique scalar speed and risk heads")

    file_heads = None if scalars_only else heads
    head_bytes = sum(math.prod(head["output_shape"]) * 8 for head in file_heads or ())
    capture_limit = output_quota if output_quota is not None else DEFAULT_OUTPUT_QUOTA_BYTES
    if head_bytes > capture_limit:
        raise WorkerError("output-quota-exceeded", "declared heads exceed output quota")
    capture_limit -= head_bytes
    captured = {}
    hooks = []
    if len(tap_layers) != len(set(tap_layers)):
        raise WorkerError("invalid-request", "duplicate requested tap layer")
    named = dict(model.named_modules())
    capabilities = _model_tap_capabilities(model)
    selected_invocations = capabilities.get("invocations", {})
    invocation_counts = {}
    edit_fired = False
    captured_bytes = 0
    hook_layers = list(tap_layers)
    rank1 = edit is not None and "mode" in edit
    rank1_apply = None
    if edit is not None:
        if edit["tap"] not in capabilities["write"]:
            raise WorkerError("unsupported-edit", "tap is not declared readable and writable")
        if edit["tap"] not in named:
            raise WorkerError("worker-error", "requested write tap layer is unavailable")
        if rank1:
            rank1_apply = _rank1_edit_fn(edit, edit_direction)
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
                        tensor = rank1_apply(tensor) if rank1 else _apply_activation_edit(tensor, edit)
                        edit_fired = True
                        if tensor is original_tensor:
                            replacement = out
                        else:
                            replacement = _replace_tap_output(parents, tensor)
                    if lname in tap_layers:
                        stored = _cpu_f64(tensor)
                        if pool_tokens and stored.ndim == 3:
                            # Token taps [B, N, D] pool to one vector per sample [B, D].
                            stored = stored.mean(dim=1)
                        if stored.numel() * 8 > MAX_ARRAY_BYTES:
                            raise WorkerError("output-quota-exceeded", "tap array exceeds byte limit")
                        previous_bytes = captured[lname].nbytes if lname in captured else 0
                        next_bytes = captured_bytes - previous_bytes + stored.numel() * 8
                        if next_bytes > capture_limit:
                            raise WorkerError("output-quota-exceeded", "tap captures exceed quota")
                        captured[lname] = stored.clone().numpy()
                        captured_bytes = next_bytes
                    return replacement
                return _hook

            hooks.append(named[layer].register_forward_hook(_make_hook(layer)))

        # Constructors may consume RNG state. The forward seed is independent
        # of the initialization seed and of earlier requests in this process.
        _seed_nexar(seed)
        if is_badas3:
            x = _prepare_badas3_tensor(frames, model.config, model_device)
            dev_type = torch.device(model_device).type
            speed_inputs = {"speed_source": "head"}
            if sensor_speed is not None:
                speed_inputs = {
                    "speed_source": "sensor",
                    "speed_mps": torch.tensor([sensor_speed], dtype=torch.float32, device=model_device),
                }
            with torch.no_grad():
                if dev_type in ("cuda", "mps"):
                    with torch.autocast(device_type=dev_type, dtype=torch.bfloat16):
                        tokens = model.encode(x)
                    outputs = model.from_tokens(tokens.float(), **speed_inputs)
                else:
                    outputs = model(pixel_values_videos=x, **speed_inputs)
        else:
            x = torch.from_numpy(frames).to(model_device)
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
        "schema": SCHEMA, "model_mode": "badas3" if is_badas3 else "nexar-hf",
        "device": model_device,
        "authorization": authorization(),
    }
    if is_badas3:
        extra, badas3_arrays = _extract_badas3_outputs(outputs, declarations)
        speed_mps, collision_risk = _validate_nexar_outputs(
            tap_layers, captured, extra["speed_mps"], extra["collision_risk"],
        )
        result.update(extra)
        result.update(speed_mps=speed_mps, collision_risk=collision_risk,
                      speed_source=speed_inputs["speed_source"], trajectory_dt_s=float(model.config.dt))
    elif file_heads is None:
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
    if file_heads is not None:
        for head in file_heads:
            name = head["name"]
            if is_badas3:
                array = badas3_arrays[name]
            else:
                array = _head_array(outputs, head)
                result["heads"][name] = {"kind": head["kind"], "shape": list(array.shape)}
                if name in aliases:
                    result[aliases[name]] = float(array.item())
            enqueue(head_output_names[name], array)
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
        resolved_device = _resolve_device(self.device)
        if _is_badas3_dir(self.model_dir):
            _disable_hf_progress_bars()
            from badas3 import BADAS3Config, BADAS3Model

            self.close()
            _seed_nexar(init_seed if init == "random" else 0)
            if init == "random":
                config = BADAS3Config.from_pretrained(self.model_dir, local_files_only=True)
                _seed_nexar(init_seed)
                model = BADAS3Model(config)
            else:
                model = BADAS3Model.from_pretrained(self.model_dir, local_files_only=True)
            self._model = model.eval().to(resolved_device)
            self._model_key = key
            return self._model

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
        self._model = model.eval().to(resolved_device)
        self._model_key = key
        return self._model

    def describe(self) -> dict:
        if self.mode == "synthetic":
            return {
                "device": "cpu",
                "input": {"dtype": "<f8", "rank": 2},
                "heads": [
                    {"name": "speed_mps", "kind": "speed", "output_shape": []},
                    {"name": "collision_risk", "kind": "collision-risk", "output_shape": []},
                ],
                "taps": {"read": [], "write": [], "arbitrary_read_names": True},
                "latent_dim": self.latent_dim,
                "supports_random_init": False,
            }
        model = self._model if self._model is not None else self._load_model()
        if _is_badas3_model(model):
            return {**_describe_badas3(model), "device": _model_device(model, self.device)}
        from transformers import AutoModel

        configuration = model.config.to_dict()
        input_spec = _declared_input(model)
        heads = _declared_heads(model)
        # These are release facts only when the checkpoint supplies them. Empty
        # entries let the launcher reject an incomplete handshake, not guess it.
        return {
            "device": _model_device(model, self.device),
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
        try:
            info = os.fstat(fd)
            if not stat.S_ISREG(info.st_mode) or info.st_size > MAX_ARRAY_BYTES:
                raise WorkerError("invalid-input", "array exceeds file bounds")
            update_blake3, finish_blake3 = _file_blake3(self.mode)
            synthetic = hashlib.blake2b(digest_size=32)
            count = 0
            retained = bytearray() if capture else None
            # Read the descriptor opened above, so replacing the path mid-read cannot
            # change which bytes are hashed.
            while chunk := os.read(fd, 1024 * 1024):
                count += len(chunk)
                if count > MAX_ARRAY_BYTES:
                    raise WorkerError("invalid-input", "array exceeds file bounds")
                update_blake3(chunk)
                synthetic.update(chunk)
                if retained is not None:
                    retained.extend(chunk)
        except OSError:
            raise WorkerError("invalid-input", "array is unavailable in scratch") from None
        finally:
            os.close(fd)
        payload = bytes(retained) if retained is not None else None
        return finish_blake3().hex(), synthetic.digest(), count, payload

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
        """The authenticated low-rank edit: top-level `tap` and `alpha`, `edit` naming u/v/anchor inputs."""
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

    @staticmethod
    def _rank1_edit_spec(raw_edit) -> dict:
        """The rank-1 direction edit: `edit` = {tap, mode, direction | direction_input, scale, bias}."""
        if not isinstance(raw_edit, dict):
            raise WorkerError("invalid-request", "infer-edit requires an edit parameter object")
        if set(raw_edit) - {"tap", "mode", "direction", "direction_input", "scale", "bias"}:
            raise WorkerError("invalid-request", "unknown edit field")
        tap_name = raw_edit.get("tap")
        edit_mode = raw_edit.get("mode")
        if not isinstance(tap_name, str) or not tap_name or len(tap_name) > 128:
            raise WorkerError("invalid-request", "invalid edit tap name")
        if edit_mode not in ("add", "erase", "affine"):
            raise WorkerError("invalid-request", "unsupported edit mode")
        if ("direction" in raw_edit) == ("direction_input" in raw_edit):
            raise WorkerError("invalid-request", "edit requires exactly one of direction or direction_input")
        scale = _finite_float(raw_edit.get("scale", 1.0), "edit scale and bias must be finite numbers")
        bias = _finite_float(raw_edit.get("bias", 0.0), "edit scale and bias must be finite numbers")
        return {"tap": tap_name, "mode": edit_mode, "scale": scale, "bias": bias}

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
        # The session owns job identity, authority and the verified file
        # inventory, including the empty inventory on scalar-only requests.
        job_fields = {
            "schema": SCHEMA, "job": job, "job_id": job_id, "status": "ok",
            "authorization": authorization(), "outputs": [],
        }
        if job not in ("infer", "infer-edit"):
            if inputs or params:
                raise WorkerError("invalid-request", "this job accepts no inputs or parameters")
            job_fields["model_mode"] = self.mode
            if job == "describe":
                with redirect_stdout(sys.stderr):
                    job_fields["description"] = self.describe()
            else:
                self.close()
            return job_fields

        allowed_params = {"seed", "tap_layers", "init", "init_seed", "pool_tokens"}
        if self.mode == "nexar-hf":
            allowed_params.update(("head_sidecars", "sensor_speed_mps"))
        if job == "infer-edit":
            if self.mode == "synthetic":
                raise WorkerError("unsupported-job", "synthetic backend has no writable taps")
            allowed_params.update(("tap", "alpha", "edit"))
        if set(params) - allowed_params:
            raise WorkerError("invalid-request", "unknown inference parameter")
        sensor_speed = _sensor_speed_mps(params)
        seed = _u64(params.get("seed", 0))
        init_seed = _u64(params.get("init_seed", 0))
        init = params.get("init", "pretrained")
        if init not in ("pretrained", "random"):
            raise WorkerError("invalid-request", "invalid initialization mode")
        if init == "random" and self.mode == "synthetic":
            raise WorkerError("unsupported-init", "random initialization is unavailable for this backend")
        pool_tokens = params.get("pool_tokens", False)
        if not isinstance(pool_tokens, bool):
            raise WorkerError("invalid-request", "pool_tokens must be a boolean")
        head_sidecars = params.get("head_sidecars", False)
        if type(head_sidecars) is not bool:
            raise WorkerError("invalid-request", "head_sidecars must be a boolean")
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

        # Two infer-edit forms share the job. The authenticated low-rank edit names its
        # write tap and alpha at the top level; the rank-1 direction edit carries a mode.
        rank1_spec = None
        if job == "infer-edit" and "tap" not in params and "alpha" not in params:
            rank1_spec = self._rank1_edit_spec(params.get("edit"))
        direction_input = None
        if rank1_spec is not None and "direction_input" in params["edit"]:
            direction_input = _name(params["edit"]["direction_input"])
        if direction_input is None:
            if len(inputs) != 1:
                raise WorkerError("invalid-request", "infer requires one named input with its BLAKE3 digest")
            frames_descriptor = inputs[0]
        else:
            if len(inputs) != 2:
                raise WorkerError("invalid-request", "infer requires named inputs with their BLAKE3 digests")
            names = []
            for item in inputs:
                if not isinstance(item, dict) or set(item) != {"name", "blake3"}:
                    raise WorkerError("invalid-request", "infer requires named inputs with their BLAKE3 digests")
                names.append(_name(item["name"]))
            if names[0] == names[1]:
                raise WorkerError("invalid-request", "duplicate input name")
            if direction_input not in names:
                raise WorkerError("invalid-request", "direction_input must be hash-verified in inputs")
            frames_descriptor = inputs[1 - names.index(direction_input)]
        frames_bytes, synthetic_digest, _ = self._verified_input(
            frames_descriptor, capture=self.mode != "synthetic",
        )
        input_name = _name(frames_descriptor["name"])
        if frames_bytes is None:
            frames = None
        elif _is_badas3_dir(self.model_dir):
            # BADAS 3.0 takes integer or float RGB windows; parse the verified bytes, never the path.
            frames = _load_numeric_npy(io.BytesIO(frames_bytes))
        else:
            frames = _read_npy_bytes(frames_bytes)
        edit, edit_direction = None, None
        if job == "infer-edit":
            if rank1_spec is None:
                edit = self._load_edit(params)
            else:
                edit = rank1_spec
                if direction_input is not None:
                    descriptor = inputs[[_name(item["name"]) for item in inputs].index(direction_input)]
                    payload, _, _ = self._verified_input(descriptor)
                    edit_direction = _read_npy_bytes(payload)
                else:
                    direction_vals = params["edit"]["direction"]
                    if not isinstance(direction_vals, list) or not direction_vals:
                        raise WorkerError("invalid-request", "edit direction must be a non-empty list of numbers")
                    edit_direction = [
                        _finite_float(v, "edit direction entries must be finite numbers")
                        for v in direction_vals
                    ]
        legacy_request = {
            "frames_npy": str(self.scratch_dir / input_name),
            "out_dir": str(self.scratch_dir), "seed": seed, "tap_layers": layers,
        }
        if sensor_speed is not None:
            legacy_request["sensor_speed_mps"] = sensor_speed
        model, heads, head_output_names = None, None, {}
        scalars_only = False
        if self.mode != "synthetic":
            with redirect_stdout(sys.stderr):
                model = self._load_model(init, init_seed)
                if _is_badas3_model(model):
                    # Existing Rust callers request tap files and consume predictions inline.
                    heads = _describe_badas3(model)["heads"] if head_sidecars else None
                else:
                    if "head_sidecars" in params:
                        if head_sidecars or job != "infer" or layers:
                            raise WorkerError(
                                "invalid-request", "generic head_sidecars must be false on an infer job without taps",
                            )
                        scalars_only = True
                    heads = _declared_heads(model)
                if edit is not None and rank1_spec is None:
                    edit = _bind_activation_edit(edit, _model_tap_capabilities(model))
            if heads is not None and not scalars_only:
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
                    pool_tokens=pool_tokens, edit_direction=edit_direction, scalars_only=scalars_only,
                )
        if edit is not None and rank1_spec is None:
            job_fields["edit"] = {key: edit[key] for key in ("tap", "alpha", "blake3")}
            for selector in ("output_path", "invocation"):
                if selector in edit:
                    job_fields["edit"][selector] = edit[selector]
        if rank1_spec is not None:
            job_fields["edit_applied"] = {"tap": rank1_spec["tap"], "mode": rank1_spec["mode"]}
        job_fields["initialization"] = {"mode": init}
        if init == "random":
            job_fields["initialization"]["seed"] = str(init_seed)
        total = 0
        head_by_output = {filename: name for name, filename in head_output_names.items()}
        for name in all_output_names:
            digest, _, size = self._file_digests(name)
            total += size
            if total > quota:
                raise WorkerError("output-quota-exceeded", "outputs exceed shared quota")
            descriptor = {"name": name, "bytes": size, "blake3": digest}
            job_fields["outputs"].append(descriptor)
            if name in head_by_output:
                result["heads"][head_by_output[name]]["output"] = descriptor
        return {**result, **job_fields}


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
    parser.add_argument("--device", default="cpu", help="Torch device for nexar-hf mode (auto|cpu|mps|cuda|cuda:N)")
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

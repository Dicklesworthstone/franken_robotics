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
the worker accepts describe/infer/shutdown jobs until shutdown or clean EOF. Jobs
use scratch-relative input names and BLAKE3 digests, never request-supplied host
paths. Synthetic mode hashes with the checked-in, pure-stdlib BLAKE3 implementation.
Live jobs can accelerate the same digest with the optional in-process blake3 package.
"""

import argparse
from collections.abc import Mapping
from contextlib import redirect_stdout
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


def _describe_badas3(model) -> dict:
    cfg = model.config
    taps = _badas3_tap_names(model)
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
        "taps": {"read": taps, "write": taps, "token_layout": "t h w"},
        "latent_dim": int(cfg.feature_dim),
        "supports_random_init": True,
    }


def _prepare_badas3_tensor(frames, cfg, device: str):
    import numpy as np
    import torch

    if np.issubdtype(frames.dtype, np.floating) and not np.isfinite(frames).all():
        raise WorkerError("invalid-input", "input frame array contains non-finite values")
    num_frames = int(cfg.num_frames)
    image_size = int(cfg.image_size)
    if frames.ndim == 4 and frames.shape[-1] == 3:
        if frames.shape[0] != num_frames:
            raise WorkerError("invalid-input", "frame window length does not match model config")
        if frames.shape[1] <= 0 or frames.shape[2] <= 0:
            raise WorkerError("invalid-input", "frame spatial dimensions must be positive")
        if frames.dtype == np.uint8:
            proc_frames = frames
        elif np.issubdtype(frames.dtype, np.integer):
            if int(frames.min()) < 0 or int(frames.max()) > 255:
                raise WorkerError("invalid-input", "integer RGB frames must lie in [0, 255]")
            proc_frames = np.ascontiguousarray(frames, dtype=np.uint8)
        elif np.issubdtype(frames.dtype, np.floating):
            fmin = float(frames.min())
            fmax = float(frames.max())
            if fmin < 0.0 or fmax > 255.0:
                raise WorkerError(
                    "invalid-input",
                    "float RGB frame values must lie in [0, 1] or exact integer [0, 255]",
                )
            if fmax > 1.0:
                # UWM-12 render-set clips encode RGB pixels as <f4 exact integers in 0..=255
                # because UWM-01's .npy allowlist is <f4/<f8; convert losslessly to uint8 so
                # BADAS3VideoProcessor does not reject float arrays > 1.0.
                if not bool(np.all(frames == np.floor(frames))):
                    raise WorkerError(
                        "invalid-input",
                        "float RGB frames above 1.0 must be exact integer 0..255 pixels",
                    )
                proc_frames = np.rint(frames).astype(np.uint8)
            else:
                proc_frames = frames
        else:
            raise WorkerError("invalid-input", "unsupported RGB frame dtype for BADAS3")
        from badas3 import BADAS3VideoProcessor

        proc = BADAS3VideoProcessor(config=cfg)
        try:
            tensor = proc(proc_frames, return_tensors="pt")["pixel_values_videos"]
        except ValueError as err:
            raise WorkerError("invalid-input", f"BADAS3 video preprocessing rejected frames: {err}") from None
    elif frames.ndim == 5 and frames.shape == (1, 3, num_frames, image_size, image_size):
        tensor = torch.from_numpy(np.ascontiguousarray(frames, dtype=np.float32))
    elif frames.ndim == 4 and frames.shape == (3, num_frames, image_size, image_size):
        tensor = torch.from_numpy(np.ascontiguousarray(frames, dtype=np.float32)).unsqueeze(0)
    elif frames.ndim == 5 and frames.shape == (1, num_frames, 3, image_size, image_size):
        tensor = torch.from_numpy(np.ascontiguousarray(frames, dtype=np.float32)).permute(0, 2, 1, 3, 4).contiguous()
    else:
        raise WorkerError("invalid-input", "input array shape does not match BADAS3 input contract")
    if not torch.isfinite(tensor).all():
        raise WorkerError("invalid-input", "preprocessed BADAS3 input contains non-finite values")
    return tensor.to(device=device, dtype=torch.float32)


def _tensor_to_finite_list(tensor, expected_min_dims: int = 0):
    import numpy as np
    import torch

    arr = tensor.detach().to("cpu").to(dtype=torch.float64).numpy()
    if arr.ndim < expected_min_dims or not np.isfinite(arr).all():
        raise WorkerError("worker-error", "model produced non-finite head tensor")
    return arr


def _extract_badas3_outputs(outputs) -> dict:
    import numpy as np

    speed_arr = _tensor_to_finite_list(outputs.speed_mps).reshape(-1)
    risk_arr = _tensor_to_finite_list(outputs.risk_prob).reshape(-1)
    risk_logit_arr = _tensor_to_finite_list(outputs.risk_logit).reshape(-1)
    pose_arr = _tensor_to_finite_list(outputs.pose_xy, 2)[0]
    traj_arr = _tensor_to_finite_list(outputs.trajectory_xy, 3)[0]
    logits_arr = _tensor_to_finite_list(outputs.trajectory_logits, 1)[0]
    if speed_arr.size != 1 or risk_arr.size != 1 or risk_logit_arr.size != 1:
        raise WorkerError("worker-error", "BADAS3 scalar head did not have batch size 1")
    shifted = logits_arr - float(np.max(logits_arr))
    exp_l = np.exp(shifted)
    probs_arr = exp_l / float(np.sum(exp_l))
    best_idx = int(np.argmax(logits_arr))
    speed_mps = float(speed_arr[0])
    risk_prob = float(risk_arr[0])
    risk_logit = float(risk_logit_arr[0])
    return {
        "speed_mps": speed_mps,
        "collision_risk": risk_prob,
        "risk_logit": risk_logit,
        "pose_xy": pose_arr.tolist(),
        "trajectory_xy": traj_arr.tolist(),
        "trajectory_logits": logits_arr.tolist(),
        "trajectory_mode_probs": probs_arr.tolist(),
        "trajectory_best_mode": best_idx,
        "trajectory_best_xy": traj_arr[best_idx].tolist(),
        "heads": {
            "speed_mps": {"kind": "speed", "shape": [1], "values": [speed_mps]},
            "risk_prob": {"kind": "collision-risk", "shape": [1], "values": [risk_prob]},
            "pose_xy": {"kind": "ego-path", "shape": list(pose_arr.shape), "values": pose_arr.reshape(-1).tolist()},
            "trajectory_xy": {
                "kind": "trajectories",
                "shape": list(traj_arr.shape),
                "values": traj_arr.reshape(-1).tolist(),
            },
        },
    }


def _make_edit_hook(edit: dict, direction_vec):
    import torch

    mode = edit["mode"]
    scale = float(edit.get("scale", 1.0))
    bias = float(edit.get("bias", 0.0))
    if not (math.isfinite(scale) and math.isfinite(bias)):
        raise WorkerError("invalid-request", "edit scale and bias must be finite")
    u_base = torch.tensor(direction_vec, dtype=torch.float32).reshape(-1)
    if u_base.numel() == 0 or not torch.isfinite(u_base).all():
        raise WorkerError("invalid-request", "edit direction must be non-empty and finite")
    if mode == "erase":
        norm = float(torch.linalg.vector_norm(u_base).item())
        if not math.isfinite(norm) or norm <= 1e-12:
            raise WorkerError("invalid-request", "erase edit direction must have non-zero norm")
        u_base = u_base / norm

    def _apply(tensor):
        if tensor.shape[-1] != u_base.numel():
            raise WorkerError("invalid-request", "edit direction width does not match tap dimension")
        orig_dtype = tensor.dtype
        # Perform projection/affine math in float32 so bfloat16 autocast on CUDA/MPS does not
        # degrade dot-product erasure accuracy over high-dimensional token spaces.
        t32 = tensor.to(dtype=torch.float32)
        u = u_base.to(device=tensor.device, dtype=torch.float32)
        view_shape = [1] * (t32.ndim - 1) + [u.numel()]
        u_view = u.view(*view_shape)
        if mode == "add":
            out = t32 + (scale * u_view)
        elif mode == "erase":
            proj = (t32 * u_view).sum(dim=-1, keepdim=True)
            out = t32 - proj * u_view + (bias * u_view)
        elif mode == "affine":
            out = (scale * t32) + (bias * u_view)
        else:
            raise WorkerError("invalid-request", "unsupported edit mode")
        return out.to(dtype=orig_dtype)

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
    import numpy as np

    try:
        loaded = np.load(path, allow_pickle=False)
    except (ValueError, EOFError, OSError):
        raise WorkerError("invalid-input", "malformed or unsupported .npy input") from None
    if not isinstance(loaded, np.ndarray):
        close = getattr(loaded, "close", None)
        if callable(close):
            close()
        raise WorkerError("invalid-input", "expected a single .npy ndarray, not an archive")
    if not (np.issubdtype(loaded.dtype, np.floating) or np.issubdtype(loaded.dtype, np.integer)):
        raise WorkerError("invalid-input", "input .npy array must have numeric dtype")
    if loaded.size == 0:
        raise WorkerError("invalid-input", "input .npy array cannot be empty")
    if np.issubdtype(loaded.dtype, np.floating) and not np.isfinite(loaded).all():
        raise WorkerError("invalid-input", "input .npy array contains non-finite values")
    return loaded


def run_nexar_hf(
    req: dict,
    model_dir: str,
    device: str,
    *,
    model=None,
    output_names=None,
    output_quota=None,
    pool_tokens: bool = False,
    edit: dict | None = None,
    edit_direction=None,
) -> dict:
    # Imported lazily so --mode synthetic needs zero external packages.
    import numpy as np
    import torch

    seed = _u64(req.get("seed", 0))
    _seed_nexar(seed)
    resolved_device = _resolve_device(device)

    frames = _load_numeric_npy(req["frames_npy"])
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
    model_device = str(next(model.parameters()).device) if any(True for _ in model.parameters()) else resolved_device

    captured = {}
    hooks = []
    named = dict(model.named_modules())
    try:
        if edit is not None:
            edit_tap = edit["tap"]
            if edit_tap not in named:
                raise WorkerError("worker-error", "requested write tap layer is unavailable")
            if is_badas3 and edit_tap not in _badas3_tap_names(model):
                raise WorkerError("invalid-request", "requested tap is not a declared BADAS3 write tap")
            hooks.append(named[edit_tap].register_forward_hook(_make_edit_hook(edit, edit_direction)))

        for layer in tap_layers:
            if layer not in named:
                raise WorkerError("worker-error", "requested tap layer is unavailable")

            def _make_hook(lname: str):
                def _hook(_mod, _inp, out):
                    tensor = out[0] if isinstance(out, (tuple, list)) else out
                    t_cpu = tensor.detach().to("cpu").to(dtype=torch.float64)
                    if pool_tokens and t_cpu.ndim == 3:
                        t_cpu = t_cpu.mean(dim=1)
                    captured[lname] = t_cpu.numpy()

                return _hook

            hooks.append(named[layer].register_forward_hook(_make_hook(layer)))

        # Constructors may consume RNG state. The forward seed is independent
        # of the initialization seed and of earlier requests in this process.
        _seed_nexar(seed)
        if is_badas3:
            x = _prepare_badas3_tensor(frames, model.config, model_device)
            dev_type = torch.device(model_device).type
            with torch.no_grad():
                if dev_type in ("cuda", "mps"):
                    with torch.autocast(device_type=dev_type, dtype=torch.bfloat16):
                        tokens = model.encode(x)
                    outputs = model.from_tokens(tokens.float())
                else:
                    outputs = model(pixel_values_videos=x)
        else:
            x = torch.from_numpy(frames).to(model_device)
            with torch.no_grad():
                outputs = model(x)
    finally:
        for h in hooks:
            h.remove()

    if is_badas3:
        extra = _extract_badas3_outputs(outputs)
        speed_mps, collision_risk = _validate_nexar_outputs(
            tap_layers, captured, extra["speed_mps"], extra["collision_risk"],
        )
    else:
        extra = {}
        speed_mps, collision_risk = _validate_nexar_outputs(
            tap_layers,
            captured,
            _nexar_scalar(outputs, "speed_mps"),
            _nexar_scalar(outputs, "collision_risk"),
        )

    pending = []
    total_bytes = 0
    for layer in tap_layers:
        arr = captured[layer]
        safe_name = output_names[layer] if output_names is not None else _safe_layer_filename(layer)
        if arr.nbytes > MAX_ARRAY_BYTES:
            raise WorkerError("output-quota-exceeded", "tap array exceeds byte limit")
        if not np.isfinite(arr).all():
            raise WorkerError("worker-error", "model produced a non-finite activation")
        buffer = io.BytesIO()
        np.save(buffer, np.ascontiguousarray(arr, dtype=np.float64), allow_pickle=False)
        payload = buffer.getvalue()
        total_bytes += len(payload)
        if output_quota is not None and total_bytes > output_quota:
            raise WorkerError("output-quota-exceeded", "tap outputs exceed quota")
        pending.append((safe_name, payload))
    for safe_name, payload in pending:
        with open(os.path.join(out_dir, safe_name), "xb" if output_names is not None else "wb") as handle:
            handle.write(payload)

    resp = {
        "schema": "frob.wm.ipc/1",
        "model_mode": "badas3" if is_badas3 else "nexar-hf",
        "speed_mps": speed_mps,
        "collision_risk": collision_risk,
        "authorization": {
            "execution_authorized": False,
            "hardware_safety_signoff": False,
            "sim_to_real_certified": False,
        },
    }
    resp.update(extra)
    return resp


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
            return _describe_badas3(model)
        from transformers import AutoModel

        configuration = model.config.to_dict()
        # These are release facts only when the checkpoint supplies them. Empty
        # entries let the launcher reject an incomplete handshake, not guess it.
        return {
            "input": configuration.get("input", {}),
            "heads": configuration.get("heads", []),
            "taps": {"read": [name for name, _ in model.named_modules() if name], "write": []},
            "supports_random_init": callable(getattr(AutoModel, "from_config", None)),
        }

    def _file_digests(self, name: str):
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
            while chunk := os.read(fd, 1024 * 1024):
                count += len(chunk)
                if count > MAX_ARRAY_BYTES:
                    raise WorkerError("invalid-input", "array exceeds file bounds")
                update_blake3(chunk)
                synthetic.update(chunk)
        except OSError:
            raise WorkerError("invalid-input", "array is unavailable in scratch") from None
        finally:
            os.close(fd)
        return finish_blake3().hex(), synthetic.digest(), count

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
        if job in ("describe", "shutdown"):
            if inputs or params:
                raise WorkerError("invalid-request", "this job accepts no inputs or parameters")
            if job == "describe":
                with redirect_stdout(sys.stderr):
                    response["description"] = self.describe()
            else:
                self.close()
            return response

        allowed_params = {"seed", "tap_layers", "init", "init_seed", "pool_tokens"}
        if job == "infer-edit":
            allowed_params.add("edit")
        if set(params) - allowed_params:
            raise WorkerError("invalid-request", "unknown inference parameter")
        seed = _u64(params.get("seed", 0))
        init_seed = _u64(params.get("init_seed", 0))
        init = params.get("init", "pretrained")
        if init not in ("pretrained", "random"):
            raise WorkerError("invalid-request", "invalid initialization mode")
        if init == "random" and self.mode == "synthetic":
            raise WorkerError("unsupported-init", "random initialization is unavailable for this backend")
        if job == "infer-edit" and self.mode == "synthetic":
            raise WorkerError("unsupported-job", "infer-edit is unavailable for the synthetic backend")
        pool_tokens = params.get("pool_tokens", False)
        if not isinstance(pool_tokens, bool):
            raise WorkerError("invalid-request", "pool_tokens must be a boolean")
        layers = params.get("tap_layers", [])
        if not isinstance(layers, list) or len(layers) > 256:
            raise WorkerError("invalid-request", "invalid tap list")
        output_names = {}
        folded_names = set()
        for layer in layers:
            if not isinstance(layer, str) or len(layer) > 128:
                raise WorkerError("invalid-request", "invalid tap name")
            try:
                leaf = _safe_layer_filename(layer)
            except ValueError:
                raise WorkerError("invalid-request", "invalid tap name") from None
            name = _name(f"{job_id}.{leaf}")
            if name.casefold() in folded_names:
                raise WorkerError("invalid-request", "tap output names collide")
            folded_names.add(name.casefold())
            output_names[layer] = name
            if os.path.lexists(self.scratch_dir / name):
                raise WorkerError("output-exists", "an output file already exists")

        edit_spec = None
        edit_direction = None
        if job == "infer-edit":
            if self.mode == "synthetic":
                raise WorkerError("unsupported-job", "infer-edit is unavailable in synthetic mode")
            raw_edit = params.get("edit")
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
            has_inline = "direction" in raw_edit
            has_file = "direction_input" in raw_edit
            if has_inline == has_file:
                raise WorkerError("invalid-request", "edit requires exactly one of direction or direction_input")
            scale_val = raw_edit.get("scale", 1.0)
            bias_val = raw_edit.get("bias", 0.0)
            if (
                isinstance(scale_val, bool)
                or not isinstance(scale_val, (int, float))
                or not math.isfinite(float(scale_val))
                or isinstance(bias_val, bool)
                or not isinstance(bias_val, (int, float))
                or not math.isfinite(float(bias_val))
            ):
                raise WorkerError("invalid-request", "edit scale and bias must be finite numbers")
            edit_spec = {
                "tap": tap_name,
                "mode": edit_mode,
                "scale": float(scale_val),
                "bias": float(bias_val),
            }

        expected_inputs = 2 if (edit_spec is not None and "direction_input" in params["edit"]) else 1
        if len(inputs) != expected_inputs:
            raise WorkerError("invalid-request", "infer requires named inputs with their BLAKE3 digests")
        verified_inputs = {}
        input_order = []
        input_digests = {}
        for item in inputs:
            if not isinstance(item, dict) or set(item) != {"name", "blake3"}:
                raise WorkerError("invalid-request", "infer requires named inputs with their BLAKE3 digests")
            in_name = _name(item["name"])
            if in_name in verified_inputs:
                raise WorkerError("invalid-request", "duplicate input name")
            expected = item["blake3"]
            if not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected):
                raise WorkerError("invalid-request", "invalid input digest")
            actual, synth_d, _ = self._file_digests(in_name)
            if actual != expected:
                raise WorkerError("input-digest-mismatch", "input digest does not match")
            verified_inputs[in_name] = self.scratch_dir / in_name
            input_order.append(in_name)
            input_digests[in_name] = synth_d

        dir_input_name = None
        if edit_spec is not None:
            raw_edit = params["edit"]
            if "direction_input" in raw_edit:
                dir_input_name = _name(raw_edit["direction_input"])
                if dir_input_name not in verified_inputs:
                    raise WorkerError("invalid-request", "direction_input must be hash-verified in inputs")
                edit_direction = _load_numeric_npy(verified_inputs[dir_input_name])
            else:
                direction_vals = raw_edit["direction"]
                if not isinstance(direction_vals, list) or not direction_vals:
                    raise WorkerError("invalid-request", "edit direction must be a non-empty list of numbers")
                if any(isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(float(v)) for v in direction_vals):
                    raise WorkerError("invalid-request", "edit direction entries must be finite numbers")
                edit_direction = [float(v) for v in direction_vals]

        frames_candidates = [n for n in input_order if n != dir_input_name]
        if len(frames_candidates) != 1:
            raise WorkerError("invalid-request", "infer requires exactly one frames input")
        first_input_name = frames_candidates[0]
        synthetic_digest = input_digests[first_input_name]

        legacy_request = {
            "frames_npy": str(self.scratch_dir / first_input_name),
            "out_dir": str(self.scratch_dir), "seed": seed, "tap_layers": layers,
        }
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
                    model=self._load_model(init, init_seed),
                    output_names=output_names,
                    output_quota=quota,
                    pool_tokens=pool_tokens,
                    edit=edit_spec,
                    edit_direction=edit_direction,
                )
        response.update(result)
        response["initialization"] = {"mode": init}
        if init == "random":
            response["initialization"]["seed"] = str(init_seed)
        if edit_spec is not None:
            response["edit_applied"] = {"tap": edit_spec["tap"], "mode": edit_spec["mode"]}
        total = 0
        for layer in layers:
            name = output_names[layer]
            digest, _, size = self._file_digests(name)
            total += size
            if total > quota:
                raise WorkerError("output-quota-exceeded", "tap outputs exceed quota")
            response["outputs"].append({"name": name, "bytes": size, "blake3": digest})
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
    parser.add_argument("--serve", action="store_true", help="Serve framed describe/infer/shutdown jobs until shutdown or EOF")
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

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
"""

import argparse
import hashlib
import json
import math
import os
import struct
import sys

MAX_IPC_FRAME_BYTES = 16 * 1024 * 1024


def _safe_layer_filename(layer: str) -> str:
    if not layer or ".." in layer or "\\" in layer or "\x00" in layer:
        raise ValueError(f"unsafe tap_layer name `{layer}`")
    return layer.replace("/", "_") + ".npy"


def write_npy_f64(path: str, shape: tuple, values: list[float]) -> None:
    if len(shape) == 1:
        shape_str = f"({shape[0]},)"
    else:
        shape_str = "(" + ", ".join(str(d) for d in shape) + ")"
    hdr = f"{{'descr': '<f8', 'fortran_order': False, 'shape': {shape_str}, }}"
    pad = (64 - ((10 + len(hdr) + 1) % 64)) % 64
    hdr_bytes = (hdr + " " * pad + "\n").encode("ascii")
    with open(path, "wb") as f:
        f.write(b"\x93NUMPY\x01\x00")
        f.write(struct.pack("<H", len(hdr_bytes)))
        f.write(hdr_bytes)
        f.write(struct.pack(f"<{len(values)}d", *values))


def read_npy_bytes_digest(path: str) -> bytes:
    with open(path, "rb") as f:
        return hashlib.blake2b(f.read(), digest_size=32).digest()


def run_synthetic(req: dict, latent_dim: int) -> dict:
    frames_path = req["frames_npy"]
    out_dir = req["out_dir"]
    seed = int(req.get("seed", 0))
    tap_layers = req.get("tap_layers", [])
    os.makedirs(out_dir, exist_ok=True)

    digest = read_npy_bytes_digest(frames_path)
    base_val = struct.unpack("<Q", digest[:8])[0] / float(2**64)
    speed_mps = round(5.0 + 20.0 * base_val, 6)
    collision_risk = round(0.05 + 0.85 * ((base_val * 3.17) % 1.0), 6)

    for l_idx, layer in enumerate(tap_layers):
        vals = [
            math.sin(base_val * 6.2831853 + 0.31 * j + 0.17 * l_idx + 1e-4 * (seed & 0xFF))
            for j in range(latent_dim)
        ]
        safe_name = _safe_layer_filename(layer)
        write_npy_f64(os.path.join(out_dir, safe_name), (1, latent_dim), vals)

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


def run_nexar_hf(req: dict, model_dir: str, device: str) -> dict:
    # Imported lazily so --mode synthetic needs zero external packages.
    import numpy as np
    import torch
    from transformers import AutoModel

    seed = int(req.get("seed", 0))
    torch.manual_seed(seed)
    if torch.cuda.is_available():
        torch.cuda.manual_seed_all(seed)
    torch.use_deterministic_algorithms(True, warn_only=True)

    frames = np.load(req["frames_npy"])
    out_dir = req["out_dir"]
    tap_layers = req.get("tap_layers", [])
    os.makedirs(out_dir, exist_ok=True)

    model = AutoModel.from_pretrained(model_dir, trust_remote_code=True, local_files_only=True)
    model.eval().to(device)

    captured = {}
    hooks = []
    named = dict(model.named_modules())
    for layer in tap_layers:
        if layer not in named:
            raise KeyError(f"requested tap_layer `{layer}` not found in model modules")

        def _make_hook(lname: str):
            def _hook(_mod, _inp, out):
                tensor = out[0] if isinstance(out, (tuple, list)) else out
                captured[lname] = tensor.detach().to("cpu", dtype=torch.float64).numpy()
            return _hook

        hooks.append(named[layer].register_forward_hook(_make_hook(layer)))

    try:
        x = torch.from_numpy(frames).to(device)
        with torch.no_grad():
            outputs = model(x)
    finally:
        for h in hooks:
            h.remove()

    for layer, arr in captured.items():
        safe_name = _safe_layer_filename(layer)
        np.save(os.path.join(out_dir, safe_name), np.ascontiguousarray(arr, dtype=np.float64))

    speed_mps = float(getattr(outputs, "speed_mps", 0.0))
    collision_risk = float(getattr(outputs, "collision_risk", 0.0))
    return {
        "schema": "frob.wm.ipc/1",
        "model_mode": "nexar-hf",
        "speed_mps": speed_mps,
        "collision_risk": collision_risk,
        "authorization": {
            "execution_authorized": False,
            "hardware_safety_signoff": False,
            "sim_to_real_certified": False,
        },
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="FrankenRobotics Track-A World Model IPC Worker")
    parser.add_argument("--mode", choices=["synthetic", "nexar-hf"], default="synthetic")
    parser.add_argument("--model-dir", default="", help="Local checkpoint directory under BIG_SCRATCH")
    parser.add_argument("--device", default="cpu", help="Torch device for nexar-hf mode (cpu|mps|cuda)")
    parser.add_argument("--latent-dim", type=int, default=16)
    args = parser.parse_args()

    raw_len = sys.stdin.buffer.read(4)
    if len(raw_len) != 4:
        sys.stderr.write("frob.wm.ipc/1: missing 4-byte length prefix\n")
        return 2
    payload_len = struct.unpack("<I", raw_len)[0]
    if payload_len > MAX_IPC_FRAME_BYTES:
        sys.stderr.write(
            f"frob.wm.ipc/1: request payload {payload_len} exceeds cap {MAX_IPC_FRAME_BYTES}\n"
        )
        return 2
    raw_req = sys.stdin.buffer.read(payload_len)
    if len(raw_req) != payload_len:
        sys.stderr.write("frob.wm.ipc/1: truncated request payload\n")
        return 2

    try:
        req = json.loads(raw_req.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        sys.stderr.write(f"frob.wm.ipc/1: malformed JSON request: {exc}\n")
        return 2
    if req.get("schema") != "frob.wm.ipc/1":
        sys.stderr.write(f"frob.wm.ipc/1: unsupported schema {req.get('schema')}\n")
        return 2

    if args.mode == "synthetic":
        resp = run_synthetic(req, args.latent_dim)
    else:
        if not args.model_dir:
            sys.stderr.write("frob.wm.ipc/1: --model-dir required for --mode nexar-hf\n")
            return 2
        resp = run_nexar_hf(req, args.model_dir, args.device)

    resp_bytes = json.dumps(resp, sort_keys=True, separators=(",", ":")).encode("utf-8")
    sys.stdout.buffer.write(struct.pack("<I", len(resp_bytes)))
    sys.stdout.buffer.write(resp_bytes)
    sys.stdout.buffer.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

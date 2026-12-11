#!/usr/bin/env python3
"""Export the released camera model for the kitchen's on-device WebGPU worker."""

import argparse
import hashlib
import hmac
import json
import shutil
from pathlib import Path
from tempfile import TemporaryDirectory

MODEL_ID = "empiricearth/badas-3.0@3.10.0"
WEIGHTS = "ef0e12517cbea460e644e8aa6153f52923306b1cc7651fc74ed5551688c011c7"
SCHEMA = "frob.badas.webgpu/1"
PART_BYTES = 24 * 1024**2


def write_graph(source, output):
    """Split below the website's individual asset limit. Pin the reassembled ONNX bytes."""
    digest = hashlib.sha256()
    parts = []
    with source.open("rb") as stream:
        while block := stream.read(PART_BYTES):
            digest.update(block)
            name = f"{source.stem}.{len(parts):03}.bin"
            with (output / name).open("xb") as part:
                part.write(block)
            parts.append({"url": name, "bytes": len(block)})
    return {"bytes": source.stat().st_size, "sha256": digest.hexdigest(), "parts": parts}


def export(checkpoint, destination):
    import onnx
    import torch
    from badas3 import BADAS3Model
    from badas3.export import patch_vjepa2_rope_for_onnx

    with (checkpoint / "model.safetensors").open("rb") as source:
        if not hmac.compare_digest(hashlib.file_digest(source, "sha256").hexdigest(), WEIGHTS):
            raise ValueError(f"expected released {MODEL_ID} weights")
    torch.set_num_threads(3)
    torch.set_num_interop_threads(1)
    torch.backends.mha.set_fastpath_enabled(False)
    if not patch_vjepa2_rope_for_onnx():
        raise RuntimeError("the installed BADAS package lacks its V-JEPA2 export path")
    model = BADAS3Model.from_pretrained(checkpoint, local_files_only=True).eval()
    if len(model.encoder.layer) != 40 or model.config.image_size != 256 or model.config.num_frames != 16:
        raise ValueError("unexpected checkpoint configuration")

    class Stem(torch.nn.Module):
        def __init__(self):
            super().__init__()
            self.emb = model.encoder.embeddings

        def forward(self, video):
            return self.emb(video.permute(0, 2, 1, 3, 4))

    class Block(torch.nn.Module):
        def __init__(self, layer):
            super().__init__()
            self.layer = layer

        def forward(self, tokens):
            return self.layer(tokens)[0]

    class Heads(torch.nn.Module):
        def __init__(self):
            super().__init__()
            self.norm = model.encoder.layernorm
            self.pool = model.pool
            self.trajectory_head = model.trajectory_head
            self.risk_head = model.risk_head
            self.speed_head = model.speed_head
            self.pose_head = model.pose_head
            self.config = model.config

        def forward(self, tokens, sensor_speed):
            h = BADAS3Model.heads(self, self.norm(tokens), None)
            # The release selector scores paths integrated with measured velocity. The
            # worker integrates its selected raw controls with the native stopping rule.
            _, logits = BADAS3Model.rank_modes(self, h, sensor_speed, stop=False)
            return (logits, h["trajectory_controls"], h["risk_logit"],
                    model.speed_from_head(h["speed_raw"]), h["pooled_tokens"].mean(dim=1))

    destination.mkdir(parents=True, exist_ok=False)
    graphs = {}
    with TemporaryDirectory(dir=destination.parent) as temp, torch.inference_mode():
        def emit(name, module, inputs, names, outputs):
            path = Path(temp) / name
            torch.onnx.export(module.eval(), inputs, str(path), opset_version=18, dynamo=False,
                              input_names=names, output_names=outputs)
            onnx.checker.check_model(str(path))
            graphs[name] = write_graph(path, destination)
            print(f"{name} {graphs[name]['bytes']:,} bytes", flush=True)

        video = torch.zeros((1, 3, 16, 256, 256), dtype=torch.float32)
        tokens = torch.zeros((1, 2048, 1408), dtype=torch.float32)
        emit("stem.onnx", Stem(), (video,), ["rgb"], ["tokens"])
        for index, layer in enumerate(model.encoder.layer):
            emit(f"layer-{index}.onnx", Block(layer), (tokens,), ["tokens"], ["next"])
        emit("heads.onnx", Heads(), (tokens, torch.ones(1)), ["tokens", "sensor_speed"],
             ["logits", "controls", "risk_logit", "visual_speed", "latent"])

    for name in ["LICENSE", "LICENSE-WEIGHTS", "NOTICE"]:
        shutil.copyfile(checkpoint / name, destination / name)
    manifest = {"schema": SCHEMA, "model_id": MODEL_ID, "checkpoint_sha256": WEIGHTS,
                "precision": "fp32", "graphs": graphs}
    path = destination / "manifest.json"
    path.write_text(json.dumps(manifest, separators=(",", ":")) + "\n", encoding="utf-8")
    print(f"manifest.json SHA-256 {hashlib.sha256(path.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, epilog=(
        "Use the released badas3 Python environment with PyTorch, transformers and ONNX "
        "(qualified with torch 2.15.0, transformers 5.25.1, onnx 1.23.2). "
        "Allow 9 GiB of disk. The new output directory contains pinned FP32 graph parts and licenses. "
        "Serve these as static assets. Pass the printed manifest digest to badas_webgpu_worker.mjs. "
        "The worker expects onnxruntime-web 1.31.1's ort.webgpu.min.mjs, "
        "ort-wasm-simd-threaded.asyncify.mjs, its WASM pieces with load-wasm.mjs, and a bundled @noble/hashes blake3.mjs "
        "beside it in badas-runtime/."
    ))
    parser.add_argument("--checkpoint", required=True, type=Path, help="local unmodified 3.10.0 release")
    parser.add_argument("--out", required=True, type=Path, help="new output directory on a large disk")
    args = parser.parse_args()
    export(args.checkpoint, args.out)

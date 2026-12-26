"""Compare synchronized physical and replayed RGB windows with a released BADAS3 checkpoint.

Run locally with --real physical.json --replay simulated.json --model-dir CHECKPOINT
--scratch-dir PRIVATE_SCRATCH. Each JSON manifest has this structure:

  {"source":"physical-camera","capture_id":"run-1","world_frame":"surveyed-kitchen",
   "body_frame":"base_link","speed_source":"robot-odometry",
   "camera":{"width":256,"height":256,"intrinsics":[fx,fy,cx,cy],
             "body_from_camera":[x,y,z,qx,qy,qz,qw]},
   "rgb":{"path":"physical.npy","sha256":"..."},
   "exposures":[{"time_s":0,"world_from_body":[x,y,z,qx,qy,qz,qw],"speed_mps":0}, ...]}

Use rectified pinhole RGB8 in .npy [N,H,W,3], lens axes right/down/forward,
positions in metres and unit quaternions. Both clocks must already be synchronized.
Log an independently measured SE(3) chassis pose and odometry speed at each
camera exposure. For a rigid calibrated camera set camera.body_from_camera.
For an articulated camera omit that constant and log body_from_camera from
measured joint transforms at every exposure. Export the corresponding accepted
simulator poses, active camera matrices, and simulator odometry on the same clock.
In the kitchen, capture_eye_trajectory.mjs --calibration-dir DIR exports the
per-exposure SE(3) manifest and RGB array alongside its planar trajectory JSONL.
Set --replay-of on a run that follows the recorded route. N must be a multiple
of 16. The replay uses source "simulation-replay", speed_source
"simulator-odometry", a distinct capture_id and replay_of_sha256 equal to the
physical manifest's file digest. Capture provenance is declared by the operator.
For an instrument control, --render-reference accepts a "simulation-camera"
reference and labels the result as simulated. Physical mode rejects copied
16-frame windows before loading weights. The report identifies the worker's
actual device for both passes. Neither mode certifies UWM-09.
"""

import argparse
import hashlib
import io
import json
import math
import os
import re
import stat
import sys
import tempfile
from pathlib import Path, PurePosixPath
from typing import NamedTuple

import numpy as np

try:
    from .nexar_wm_client import ClientError, WorkerClient
    from .nexar_wm_interventions import _bad_constant, _json_object
except ImportError:
    from nexar_wm_client import ClientError, WorkerClient
    from nexar_wm_interventions import _bad_constant, _json_object


WINDOW_FRAMES = 16


class PairError(ValueError):
    """The recordings do not carry the required matching evidence."""


class Recording(NamedTuple):
    manifest: dict
    digest: str
    images: np.ndarray
    intrinsics: np.ndarray
    mount: np.ndarray
    times: np.ndarray
    poses: np.ndarray
    speeds: np.ndarray


def _read_bounded_fd(fd, limit, label):
    try:
        with os.fdopen(fd, "rb") as f:
            info = os.fstat(f.fileno())
            if not stat.S_ISREG(info.st_mode) or info.st_size > limit:
                raise PairError(f"expected a regular file of at most {limit} bytes: {label}")
            data = f.read(limit + 1)
    except OSError as exc:
        raise PairError(f"cannot read regular file {label}: {exc}") from None
    if len(data) > limit:
        raise PairError(f"file grew beyond its size limit: {label}")
    return data


def read_bounded(path, limit):
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    try:
        fd = os.open(path, flags)
    except OSError as exc:
        raise PairError(f"expected a regular non-symlink file of at most {limit} bytes: {path}: {exc}") from None
    return _read_bounded_fd(fd, limit, path)


def read_bounded_in_dir(root_dir, rel_path, limit):
    """Read a relative regular file inside `root_dir` without following symlinks or escaping."""
    if not isinstance(rel_path, str) or not rel_path or "\x00" in rel_path or "\\" in rel_path:
        raise PairError(f"rgb path must be a safe relative path within {root_dir}")
    posix = PurePosixPath(rel_path)
    if posix.is_absolute() or rel_path.startswith("/"):
        raise PairError(f"rgb path must be relative to the recording directory: {rel_path}")
    parts = [part for part in posix.parts if part != "."]
    if not parts or any(part in ("", "..", "/") for part in parts):
        raise PairError(f"rgb path cannot escape the recording directory: {rel_path}")
    dir_flags = os.O_RDONLY | getattr(os, "O_DIRECTORY", 0)
    step_dir_flags = dir_flags | getattr(os, "O_NOFOLLOW", 0)
    file_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    try:
        dir_fd = os.open(root_dir, dir_flags)
    except OSError as exc:
        raise PairError(f"cannot open recording directory {root_dir}: {exc}") from None
    try:
        for component in parts[:-1]:
            next_fd = os.open(component, step_dir_flags, dir_fd=dir_fd)
            os.close(dir_fd)
            dir_fd = next_fd
        leaf_fd = os.open(parts[-1], file_flags, dir_fd=dir_fd)
    except OSError as exc:
        raise PairError(f"rgb path must stay within recording directory without symlinks: {rel_path}: {exc}") from None
    finally:
        os.close(dir_fd)
    return _read_bounded_fd(leaf_fd, limit, root_dir / rel_path)


def scalar(value):
    if type(value) not in (int, float) or not math.isfinite(value):
        raise PairError("measurement must be a finite number")
    return float(value)


def vector(value, n):
    if not isinstance(value, list) or len(value) != n:
        raise PairError(f"expected {n} coordinates")
    return np.array([scalar(v) for v in value])


def pose(value):
    p = vector(value, 7)
    if abs(np.linalg.norm(p[3:]) - 1) > 1e-5:
        raise PairError("pose quaternion must be a unit quaternion")
    return p


def identity(value, field):
    if not isinstance(value, str) or not value.strip():
        raise PairError(f"missing {field}")
    return value


def read_record(path, source):
    if path.suffix.lower() == ".jsonl":
        raise PairError(
            "expected one calibrated recording manifest; an eye-trajectory v1 JSONL lacks "
            "per-exposure SE(3) chassis poses and calibrated camera mounts"
        )
    raw = read_bounded(path, 1024 * 1024)
    try:
        m = json.loads(raw, object_pairs_hook=_json_object, parse_constant=_bad_constant)
    except (ValueError, UnicodeError, RecursionError) as exc:
        raise PairError(f"invalid recording manifest {path}: {exc}") from exc
    if not isinstance(m, dict) or m.get("source") != source:
        raise PairError(f"expected {source} provenance in {path}")
    for key in ("capture_id", "world_frame", "body_frame"):
        identity(m.get(key), key)
    speed_source = "robot-odometry" if source == "physical-camera" else "simulator-odometry"
    if m.get("speed_source") != speed_source:
        raise PairError(f"{source} requires measured {speed_source}")
    camera = m["camera"]
    intrinsics = vector(camera["intrinsics"], 4)
    height, width = camera["height"], camera["width"]
    if (
        any(type(n) is not int or n <= 0 or n > 4096 for n in (height, width))
        or min(intrinsics[:2]) <= 0
        or not 0 <= intrinsics[2] < width
        or not 0 <= intrinsics[3] < height
    ):
        raise PairError("invalid rectified pinhole calibration")
    rows = m["exposures"]
    if not isinstance(rows, list) or not WINDOW_FRAMES <= len(rows) <= 256 or len(rows) % WINDOW_FRAMES:
        raise PairError("expected 16 to 256 exposures in complete 16-frame windows")
    if "body_from_camera" in camera:
        if any("body_from_camera" in r for r in rows):
            raise PairError("choose a rigid camera mount or measured per-exposure transforms")
        mount = pose(camera["body_from_camera"])
    else:
        if not all("body_from_camera" in r for r in rows):
            raise PairError("missing camera mount at one or more exposures")
        mount = np.stack([pose(r["body_from_camera"]) for r in rows])
    t = np.array([scalar(r["time_s"]) for r in rows])
    poses = np.stack([pose(r["world_from_body"]) for r in rows])
    speeds = np.array([scalar(r["speed_mps"]) for r in rows])
    if min(speeds) < 0 or np.max(np.abs(np.diff(t) - 0.125)) > 0.002:
        raise PairError("expected nonnegative speed and consecutive synchronized 8 Hz exposures")
    rgb = m["rgb"]
    if not isinstance(rgb, dict) or "path" not in rgb or "sha256" not in rgb:
        raise PairError("missing rgb path or sha256")
    expected = len(rows) * height * width * 3
    if expected > 128 * 1024**2:
        raise PairError("RGB input exceeds 128 MiB per recording")
    pixels = read_bounded_in_dir(path.parent, rgb["path"], expected + 4096)
    digest = hashlib.sha256(pixels).hexdigest()
    if rgb["sha256"] != digest:
        raise PairError("RGB file digest mismatch")
    # Check the shape before interpreting bytes. Never load pickled/object data.
    stream = io.BytesIO(pixels)
    version = np.lib.format.read_magic(stream)
    readers = {(1, 0): np.lib.format.read_array_header_1_0, (2, 0): np.lib.format.read_array_header_2_0}
    if version not in readers:
        raise PairError("unsupported NumPy file version")
    shape, fortran, dtype = readers[version](stream, max_header_size=2048)
    if (
        shape != (len(rows), height, width, 3)
        or dtype != np.dtype("uint8")
        or fortran
        or len(pixels) - stream.tell() != expected
    ):
        raise PairError("RGB must be row-major uint8 [exposure,height,width,3]")
    image = np.frombuffer(pixels, dtype=np.uint8, offset=stream.tell()).reshape(shape)
    return Recording(m, hashlib.sha256(raw).hexdigest(), image, intrinsics, mount, t, poses, speeds)


def pose_deltas(a, b):
    xyz = np.linalg.norm(a[..., :3] - b[..., :3], axis=-1)
    aq, bq = a[..., 3:], b[..., 3:]
    cosine = np.sum(aq * bq, axis=-1) / (np.linalg.norm(aq, axis=-1) * np.linalg.norm(bq, axis=-1))
    return float(np.max(xyz)), float(np.max(2 * np.arccos(np.clip(np.abs(cosine), 0, 1))))


def match(reference, replay, render_reference):
    a, b = reference.manifest, replay.manifest
    if b.get("replay_of_sha256") != reference.digest or a["capture_id"] == b["capture_id"]:
        raise PairError("replay must identify the exact reference manifest and a distinct capture")
    if (
        any(a[k] != b[k] for k in ("world_frame", "body_frame"))
        or reference.images.shape != replay.images.shape
        or not np.allclose(reference.intrinsics, replay.intrinsics, rtol=0, atol=1e-6)
    ):
        raise PairError("coordinate frames, image dimensions or camera intrinsics differ")
    # The unit of comparison is a model input. A difference elsewhere in a
    # long recording cannot establish independence for a copied window.
    if not render_reference:
        for start in range(0, len(reference.images), WINDOW_FRAMES):
            window = slice(start, start + WINDOW_FRAMES)
            if np.array_equal(reference.images[window], replay.images[window]):
                raise PairError(
                    f"byte-identical window at frame {start} cannot establish independent "
                    "physical and rendered views"
                )
    mount_m, mount_rad = pose_deltas(reference.mount, replay.mount)
    pose_m, pose_rad = pose_deltas(reference.poses, replay.poses)
    result = {
        "mount_m": mount_m,
        "mount_rad": mount_rad,
        "chassis_m": pose_m,
        "chassis_rad": pose_rad,
        "time_s": float(np.max(np.abs(reference.times - replay.times))),
        "speed_mps": float(np.max(np.abs(reference.speeds - replay.speeds))),
    }
    limits = {
        "mount_m": 0.001,
        "mount_rad": 0.001,
        "chassis_m": 0.02,
        "chassis_rad": 0.02,
        "time_s": 0.002,
        "speed_mps": 0.05,
    }
    for key, maximum in result.items():
        if maximum > limits[key]:
            raise PairError(f"{key} mismatch {maximum:.8g} exceeds {limits[key]}")
    return {"worst_difference": result, "limits": limits}


def replay_device(description, requested):
    """Keep the device index reported by the loaded model, including MPS and CUDA."""
    device = description.get("device")
    if description.get("model_type") != "badas3":
        raise PairError("paired replay requires a BADAS3 worker")
    if not isinstance(device, str) or not re.fullmatch(r"(cpu|mps|cuda)(?::[0-9]+)?", device):
        raise PairError("worker did not report a valid model device")
    if device.partition(":")[0] != requested:
        raise PairError("loaded BADAS3 device differs from the requested backend")
    return device


def check_inference_device(response, device):
    if response.get("model_mode") != "badas3" or response.get("device") != device:
        raise PairError("inference backend or device differs from the loaded BADAS3 model")


def infer_window(client, id_, frames, speed, tap, processor, device):
    # Keep raw byte intensities unambiguous even for nearly black windows. Passing
    # the native preprocessed tensor also bounds IPC size for full-resolution video.
    tensor = processor(frames.copy(), return_tensors="pt")["pixel_values_videos"]
    array = client.stage_array(id_ + ".npy", tensor.numpy())
    response = client.request(
        "infer",
        id_,
        inputs=[array],
        params={
            "init": "pretrained",
            "init_seed": "0",
            "seed": "1",
            "tap_layers": [tap],
            "pool_tokens": True,
            "sensor_speed_mps": speed,
        },
        output_quota_bytes=4 * 1024**2,
    )
    check_inference_device(response, device)
    if (
        response["initialization"] != {"mode": "pretrained"}
        or response["speed_source"] != "sensor"
        or not math.isclose(response["speed_mps"], speed, rel_tol=1e-6, abs_tol=1e-6)
    ):
        raise PairError("model did not use the requested checkpoint and synchronized speed")
    desc = next(o for o in response["outputs"] if o["name"] == f"{id_}.{tap}.npy")
    z = client.read_array(desc)
    mode = response["trajectory_best_mode"]
    controls = np.asarray(response["trajectory_controls"])
    if (
        z.ndim != 2
        or z.shape[0] != 1
        or z.shape[1] < 1
        or not np.isfinite(z).all()
        or controls.shape != (6, 64, 2)
        or not np.isfinite(controls).all()
        or not 0 <= mode < 6
    ):
        raise PairError("invalid trained tap or native controls")
    return (
        z[0],
        controls[mode],
        {
            "mode": mode,
            "speed_head_mps": response["speed_head_mps"],
            "collision_risk": response["collision_risk"],
            "risk_logit": response["risk_logit"],
            "trajectory_dt_s": response["trajectory_dt_s"],
            "latent_blake3": desc["blake3"],
        },
    )


def evaluate(args):
    reference = read_record(args.real, "simulation-camera" if args.render_reference else "physical-camera")
    replay = read_record(args.replay, "simulation-replay")
    checks = match(reference, replay, args.render_reference)
    try:
        from badas3 import BADAS3Config, BADAS3VideoProcessor
    except ImportError as exc:
        raise PairError("install BADAS3 and its dependencies in the replay interpreter") from exc

    config = BADAS3Config.from_pretrained(str(args.model_dir), local_files_only=True)
    processor = BADAS3VideoProcessor(config=config)
    weights = args.model_dir / "model.safetensors"
    weight_hash = hashlib.sha256()
    with weights.open("rb") as f:
        for chunk in iter(lambda: f.read(4 * 1024**2), b""):
            weight_hash.update(chunk)
    weight_digest = weight_hash.hexdigest()
    rows = []
    with (
        tempfile.TemporaryDirectory(prefix="wm-pair-", dir=args.scratch_dir) as private,
        WorkerClient(
            model_dir=args.model_dir, scratch_dir=private, device=args.device, timeout_s=120
        ) as client,
    ):
        description = client.request("describe", "describe")["description"]
        device = replay_device(description, args.device)
        for i in range(0, len(reference.images), WINDOW_FRAMES):
            # Both forwards use the same measured reference speed to isolate the changed pixels.
            window = slice(i, i + WINDOW_FRAMES)
            end = i + WINDOW_FRAMES - 1
            speed = float(reference.speeds[end])
            az, ac, ah = infer_window(
                client, f"ref_{i}", reference.images[window], speed, args.tap, processor, device
            )
            bz, bc, bh = infer_window(
                client, f"sim_{i}", replay.images[window], speed, args.tap, processor, device
            )
            denom = np.linalg.norm(az) * np.linalg.norm(bz)
            if not denom or ah["trajectory_dt_s"] != bh["trajectory_dt_s"]:
                raise PairError("undefined latent cosine or mismatched trajectory horizon")
            delta = np.mean(np.abs(ac - bc), axis=0)
            rows.append(
                {
                    "end_time_s": float(reference.times[end]),
                    "sensor_speed_mps": speed,
                    "reference": ah,
                    "replay": bh,
                    "mode_agreement": ah["mode"] == bh["mode"],
                    "replay_minus_reference_speed_head_mps": bh["speed_head_mps"] - ah["speed_head_mps"],
                    "replay_minus_reference_risk": bh["collision_risk"] - ah["collision_risk"],
                    "latent_width": az.size,
                    "latent_cosine": float(np.clip(az @ bz / denom, -1, 1)),
                    "latent_l2": float(np.linalg.norm(az - bz)),
                    "selected_accel_mae_mps2": float(delta[0]),
                    "selected_curvature_mae_inv_m": float(delta[1]),
                }
            )
    return {
        "comparison": "simulation-control" if args.render_reference else "operator-declared-physical-replay",
        "qualification": "descriptive-only",
        "device": device,
        "checkpoint_sha256": weight_digest,
        "tap": args.tap,
        "world_frame": reference.manifest["world_frame"],
        "body_frame": reference.manifest["body_frame"],
        "reference_capture_id": reference.manifest["capture_id"],
        "replay_capture_id": replay.manifest["capture_id"],
        "reference_sha256": reference.digest,
        "replay_sha256": replay.digest,
        "alignment": checks,
        "windows": rows,
    }


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    for option in ("real", "replay", "model-dir", "scratch-dir"):
        parser.add_argument("--" + option, required=True, type=Path)
    parser.add_argument(
        "--render-reference", action="store_true", help="use an explicitly simulated reference control"
    )
    parser.add_argument("--device", choices=("cpu", "mps", "cuda"), default="cpu")
    parser.add_argument("--tap", default="encoder.layer.39")
    try:
        print(json.dumps(evaluate(parser.parse_args()), allow_nan=False))
    except (
        OSError,
        ValueError,
        KeyError,
        TypeError,
        OverflowError,
        EOFError,
        RecursionError,
        StopIteration,
        ClientError,
    ) as exc:
        sys.exit(f"paired replay refused: {exc}")


if __name__ == "__main__":
    main()

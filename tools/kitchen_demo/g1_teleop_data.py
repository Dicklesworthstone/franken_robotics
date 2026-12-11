"""Load Unitree's public G1 teleoperation episodes and seal a held-out split.

Source: Hugging Face dataset unitreerobotics/G1_Dex3_ToastedBread_Dataset (Apache-2.0, LeRobot v3.0, 418 episodes at
30 fps). Each frame carries the commanded joint positions (`action`) and the measured ones (`observation.state`) for
14 arm joints and 14 Dex3 hand joints. It carries no velocities, torques, currents, PD gains, firmware or unit ids.

    venv/bin/python -I tools/kitchen_demo/g1_teleop_data.py --dataset <download dir> --out <work dir>

writes, into the work dir:
- split.json: the declared split (contiguous episode blocks, the nearest stand-in for recording sessions; the
  dataset lists no dates) and the episodes the native replay runs;
- calibration.npz: commands, states and timestamps of the calibration episodes;
- replay_commands.txt: the replayed episodes' arm commands only, as text the Rust replay reads;
- heldout_states.npz: the held-out episodes' measured states, sealed (hashed, and read only by `score`).

Reading the parquet files needs pyarrow; everything else in the comparison needs only numpy.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

import numpy as np

ARM_JOINTS = [
    "kLeftShoulderPitch", "kLeftShoulderRoll", "kLeftShoulderYaw", "kLeftElbow",
    "kLeftWristRoll", "kLeftWristPitch", "kLeftWristYaw",
    "kRightShoulderPitch", "kRightShoulderRoll", "kRightShoulderYaw", "kRightElbow",
    "kRightWristRoll", "kRightWristPitch", "kRightWristYaw",
]
# The kitchen's G1 URDF names for the same joints, in the same order.
URDF_JOINTS = [
    "left_shoulder_pitch_joint", "left_shoulder_roll_joint", "left_shoulder_yaw_joint", "left_elbow_joint",
    "left_wrist_roll_joint", "left_wrist_pitch_joint", "left_wrist_yaw_joint",
    "right_shoulder_pitch_joint", "right_shoulder_roll_joint", "right_shoulder_yaw_joint", "right_elbow_joint",
    "right_wrist_roll_joint", "right_wrist_pitch_joint", "right_wrist_yaw_joint",
]
FPS = 30.0
# Declared before any state was read: the last 40 episodes (a contiguous block, as a later session would be) are
# held out; every 9th calibration episode is also replayed natively, for the conformal band.
HELDOUT = range(378, 418)
CALIBRATION = range(0, 378)
REPLAY_CALIBRATION = range(0, 378, 9)


def check_fields(info: dict) -> None:
    """The dataset must carry what the comparison reads, in the order it reads it."""
    if info.get("codebase_version") != "v3.0" or float(info.get("fps", 0)) != FPS:
        raise ValueError(f"expected LeRobot v3.0 at {FPS} fps, got {info.get('codebase_version')} at {info.get('fps')}")
    features = info.get("features", {})
    for key in ("action", "observation.state"):
        f = features.get(key)
        if not f or f.get("dtype") != "float32" or f.get("shape") != [28]:
            raise ValueError(f"{key} must be float32 [28], got {f}")
        names = f.get("names")
        names = names[0] if names and isinstance(names[0], list) else names
        if list(names[:14]) != ARM_JOINTS:
            raise ValueError(f"{key} arm joints are {names[:14]}, expected {ARM_JOINTS}")
    for key in ("timestamp", "episode_index", "frame_index"):
        if key not in features:
            raise ValueError(f"missing {key}")


def check_episode(ep: int, t: np.ndarray, frame: np.ndarray, action: np.ndarray, state: np.ndarray) -> None:
    n = len(t)
    if not (n == len(frame) == len(action) == len(state)) or n < 2:
        raise ValueError(f"episode {ep}: ragged columns")
    if not np.array_equal(frame, np.arange(n)):
        raise ValueError(f"episode {ep}: frame_index is not 0..{n - 1}")
    if np.max(np.abs(t - frame / FPS)) > 1e-3:
        raise ValueError(f"episode {ep}: timestamps are not on the {FPS} fps grid")
    if action.shape != (n, 14) or state.shape != (n, 14) or not (np.isfinite(action).all() and np.isfinite(state).all()):
        raise ValueError(f"episode {ep}: non-finite or misshapen arm joints")


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def load(dataset: Path) -> dict[int, dict[str, np.ndarray]]:
    import pyarrow.parquet as pq  # only the loader needs pyarrow

    info = json.loads((dataset / "meta/info.json").read_text())
    check_fields(info)
    episodes: dict[int, dict[str, list]] = {}
    for f in sorted((dataset / "data").glob("chunk-*/file-*.parquet")):
        table = pq.read_table(f, columns=["episode_index", "frame_index", "timestamp", "action", "observation.state"])
        ep = np.asarray(table.column("episode_index").to_numpy())
        frame = np.asarray(table.column("frame_index").to_numpy())
        t = np.asarray(table.column("timestamp").to_numpy(), dtype=np.float64)
        action = np.asarray(table.column("action").to_pylist(), dtype=np.float64)[:, :14]
        state = np.asarray(table.column("observation.state").to_pylist(), dtype=np.float64)[:, :14]
        for e in np.unique(ep):
            m = ep == e
            d = episodes.setdefault(int(e), {"t": [], "frame": [], "action": [], "state": []})
            d["t"].append(t[m]); d["frame"].append(frame[m]); d["action"].append(action[m]); d["state"].append(state[m])
    out = {}
    for e, d in episodes.items():
        order = np.argsort(np.concatenate(d["frame"]))
        cols = {k: np.concatenate(v)[order] for k, v in d.items()}
        check_episode(e, cols["t"], cols["frame"], cols["action"], cols["state"])
        out[e] = cols
    if sorted(out) != list(range(info["total_episodes"])):
        raise ValueError("episodes missing from the data files")
    return out


def write_commands(path: Path, episodes: dict[int, dict[str, np.ndarray]], ids: list[int]) -> None:
    lines = ["# G1 arm commands (rad) at 30 fps; joints: " + " ".join(URDF_JOINTS)]
    for e in ids:
        a = episodes[e]["action"]
        lines.append(f"episode {e} {len(a)}")
        lines.extend(" ".join(f"{x:.9g}" for x in row) for row in a)
    path.write_text("\n".join(lines) + "\n")


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--dataset", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    a = ap.parse_args(argv)
    episodes = load(a.dataset)
    a.out.mkdir(parents=True, exist_ok=True)
    cal, held, replay_cal = list(CALIBRATION), list(HELDOUT), list(REPLAY_CALIBRATION)
    np.savez_compressed(a.out / "calibration.npz", **{
        f"{k}_{e}": episodes[e][k] for e in cal for k in ("t", "action", "state")})
    write_commands(a.out / "replay_commands.txt", episodes, replay_cal + held)
    np.savez_compressed(a.out / "heldout_states.npz", **{f"state_{e}": episodes[e]["state"] for e in held})
    hashes = {name: sha256(a.out / name) for name in ("calibration.npz", "replay_commands.txt", "heldout_states.npz")}
    split = {
        "dataset": "unitreerobotics/G1_Dex3_ToastedBread_Dataset",
        "license": "Apache-2.0",
        "fps": FPS,
        "arm_joints": ARM_JOINTS,
        "urdf_joints": URDF_JOINTS,
        "rule": "contiguous episode blocks (the dataset lists no recording dates); held-out = the last 40 episodes",
        "calibration": cal,
        "heldout": held,
        "replay_calibration": replay_cal,
        "frames": {str(e): int(len(episodes[e]["t"])) for e in sorted(episodes)},
        "sha256": hashes,
    }
    (a.out / "split.json").write_text(json.dumps(split, indent=1) + "\n")
    print(json.dumps({"episodes": len(episodes), "calibration": len(cal), "heldout": len(held),
                      "replayed": len(replay_cal) + len(held), "sha256": hashes}))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

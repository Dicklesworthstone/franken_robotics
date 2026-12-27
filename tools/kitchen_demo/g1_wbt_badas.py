"""BADAS 3 on Unitree G1 whole-body-teleop head video: measured IMU yaw, commanded root path, risk head.

An external-data evaluation of the partner's model on real legged-robot footage in a real kitchen (reality:
no-claim). It is not robot Reality or Parity: nothing here tests the simulator. Source: Unitree's public Apache-2.0
LeRobot v3 datasets on Hugging Face (account unitreerobotics), head stereo left camera, 640x480 AV1 at 30 fps.

Provenance (checked by `plan` on every planned episode and written into the plan): the recorded root position
(`observation.state.state_base_pose` xyz) equals the teleop target (`action.action_base_pose`) bit for bit, its z is
the commanded height, and integrating the commanded body velocity with the IMU heading reproduces the recorded path
within centimetres. So root translation is the command, not a measurement. The root quaternion is the IMU's
(`state_base_rot_quat`), and joint angles are measured. The datasets ship no camera intrinsics.

  plan    list the pre-registered windows of the downloaded episodes, audit their provenance, print the SHA-256
  run     cut each window's 16 head frames at 8 Hz, run BADAS once per declared presentation, score each window
  report  (a) BADAS heading against the measured IMU yaw, (b) BADAS translation against the commanded root path
          ("command, not measurement"), each against constant twist from the same signals, and (c) the risk head on
          this footage against the simulated kitchen windows of the constant-twist batch

Intrinsics: none ship, so each window runs under BADAS's own presentations (badas3.presentation): `generic` (no
intrinsics: the 4:3 frame on a 16:9 canvas, which is also what any pinhole of 79.6 degrees or wider gets) as the
primary, and lens-matched 70 and 60 degree pinholes as the bracket.
"""

import argparse
import hashlib
import json
import math
import subprocess
import sys
import tempfile
from fractions import Fraction
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
from tools.kitchen_demo import score_eye_trajectory as eye  # noqa: E402

SCHEMA = "frankenrobotics.kitchen.g1-wbt-badas-plan.v1"
FPS = 30
INPUT_FRAMES, INPUT_HZ = 16, 8
DT, STEPS = eye.DT, eye.STEPS
VIDEO = "observation.images.head_stereo_left"
COLUMNS = dict(pose="observation.state.state_base_pose", target="action.action_base_pose",
               imu="observation.state.state_base_rot_quat", gyro="observation.state.state_base_rot",
               command="action.base_command", waist="observation.state.waist_state_joint")
PRESENTATIONS = {"generic": None, "pinhole-70deg": 70.0, "pinhole-60deg": 60.0}
WIDTH, HEIGHT = 640, 480


def require(ok, message):
    if not ok:
        raise ValueError(message)


def cut_windows(length, fps=FPS, first_anchor_s=Fraction(2), stride_s=Fraction(17, 2)):
    """The pre-registered windows of one episode of `length` frames.

    A window ends at its anchor (the last input frame, BADAS's end-anchored convention) and needs 6.4 s of recorded
    future after it. Anchors are first_anchor_s + k * stride_s. Input i of 16 is at anchor - (15 - i) / 8 s and takes
    the video frame nearest that time (round half up), so inputs are within half a frame (1/60 s) of 8 Hz.
    """
    first_anchor_s, stride_s = Fraction(first_anchor_s), Fraction(stride_s)
    require(first_anchor_s >= Fraction(INPUT_FRAMES - 1, INPUT_HZ) and stride_s > 0, "anchor before the first input")
    last = Fraction(length - 1, fps)
    out = []
    for k in range(10_000):
        anchor = first_anchor_s + k * stride_s
        if anchor + DT * STEPS > last + Fraction(1, 10**9):
            break
        times = [anchor - Fraction(INPUT_FRAMES - 1 - i, INPUT_HZ) for i in range(INPUT_FRAMES)]
        out.append(dict(anchor_s=float(anchor), input_times_s=[float(t) for t in times],
                        frames=[math.floor(t * fps + Fraction(1, 2)) for t in times]))
    return out


def yaw_of(quaternions):
    """Heading of xyzw quaternions [rad] (rotation about z, the ZYX yaw)."""
    x, y, z, w = np.asarray(quaternions, dtype=np.float64).T
    return np.arctan2(2 * (w * z + x * y), 1 - 2 * (y * y + z * z))


def interpolate(series, times, fps=FPS):
    """Linear interpolation of per-frame samples (frame n at n / fps) at `times` [s]."""
    series = np.asarray(series, dtype=np.float64)
    x = np.asarray(times, dtype=np.float64) * fps
    require(x.min() >= 0 and x.max() <= len(series) - 1 + 1e-9, "time outside the episode")
    i = np.clip(np.floor(x).astype(int), 0, len(series) - 2)
    f = (x - i).reshape(-1, *([1] * (series.ndim - 1)))
    return series[i] * (1 - f) + series[i + 1] * f


def window_labels(xy, yaw, waist_yaw, anchor_s, fps=FPS):
    """Labels of one window from the episode's per-frame commanded root xy, unwrapped IMU yaw and waist yaw.

    path: the commanded root path over the 64 native 0.1 s steps in the anchor's IMU heading frame (forward, left);
    turn: the measured IMU yaw change at each step; torso_turn adds the measured waist yaw (the head rides the torso);
    v0: BADAS's own speed definition, |dxy| / 0.1 over the last 0.1 s (of the commanded path);
    twist: constant body twist from the same signals, (vx, vy) of the commanded path over the last 0.1 s in the anchor
    frame and the measured yaw rate over the last 0.1 s.
    """
    times = anchor_s + DT * np.arange(-1, STEPS + 1)
    p, h = interpolate(xy, times, fps), interpolate(yaw, times, fps)
    torso = h + interpolate(waist_yaw, times, fps)
    c, s = math.cos(h[1]), math.sin(h[1])
    rotate = np.array([[c, s], [-s, c]])
    path = (p[2:] - p[1]) @ rotate.T
    last = (p[1] - p[0]) @ rotate.T / DT
    turn, torso_turn = h[2:] - h[1], torso[2:] - torso[1]
    return dict(path=path, turn=turn, torso_turn=torso_turn, v0=float(np.hypot(*(p[1] - p[0])) / DT),
                twist=(float(last[0]), float(last[1]), float((h[1] - h[0]) / DT)),
                torso_wz=float((torso[1] - torso[0]) / DT),
                future=np.column_stack((path, turn)))


def path_headings(path):
    """Unwrapped heading at each step of a forward/left path; a step that does not move keeps the last heading."""
    steps = np.diff(np.vstack((np.zeros((1, 2)), np.asarray(path, dtype=np.float64))), axis=0)
    moving = np.flatnonzero(np.linalg.norm(steps, axis=1) > 1e-4)
    out = np.zeros(len(steps))
    if len(moving):
        heading = np.unwrap(np.arctan2(steps[moving, 1], steps[moving, 0]))
        for start, end, value in zip(moving, list(moving[1:]) + [len(steps)], heading):
            out[start:end] = value
    return out


def heading_scores(headings, twist_wz, turn):
    """Final and mean absolute heading error of BADAS's selected path and of constant twist [rad]."""
    t = DT * np.arange(1, STEPS + 1)
    badas, twist = np.abs(headings - turn), np.abs(twist_wz * t - turn)
    return dict(selected_mean_displacement_error_m=float(badas.mean()), selected_final_displacement_error_m=float(badas[-1]),
                constant_body_twist_mean_displacement_error_m=float(twist.mean()),
                constant_body_twist_final_displacement_error_m=float(twist[-1]))


def provenance(columns):
    """Root-pose provenance of one episode's columns (numpy arrays keyed as COLUMNS) and its frame count."""
    pose, target, imu = columns["pose"], columns["target"], columns["imu"]
    command, ts = columns["command"].astype(np.float64), np.arange(len(pose)) / FPS
    yaw = np.unwrap(yaw_of(imu))
    c, s = np.cos(yaw[:-1]), np.sin(yaw[:-1])
    world = np.column_stack((c * command[:-1, 0] - s * command[:-1, 1], s * command[:-1, 0] + c * command[:-1, 1]))
    integrated = np.vstack((np.zeros((1, 2)), np.cumsum(world * np.diff(ts)[:, None], axis=0)))
    recorded = pose[:, :2].astype(np.float64) - pose[0, :2]
    return dict(frames=int(len(pose)), position_equals_target=int(np.sum(np.all(pose[:, :3] == target[:, :3], axis=1))),
                z_equals_commanded_height=int(np.sum(pose[:, 2] == columns["command"][:, 3])),
                quaternion_equals_imu=int(np.sum(np.all(pose[:, 3:] == imu, axis=1))),
                yaw_rate_command_minus_gyro_max=float(np.abs(command[:, 2] - columns["gyro"][:, 5]).max()),
                path_length_m=float(np.linalg.norm(np.diff(recorded, axis=0), axis=1).sum()),
                integrated_command_max_error_m=float(np.linalg.norm(integrated - recorded, axis=1).max()))


def decode(video, frames, width=WIDTH, height=HEIGHT, fps=FPS, timeout_s=600):
    """RGB frames (uint8, H x W x 3) at the given 0-based frame numbers of a constant-rate video, in the order given.

    ffmpeg seeks to half a frame before the first wanted frame (an accurate seek: earlier frames are decoded and
    dropped) and decodes the span through the last one; frame n of the file is span frame n - first."""
    first, last = min(frames), max(frames)
    require(first >= 0, "expected frame numbers")
    command = ["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-threads", "2",
               "-ss", f"{max(first - .5, 0) / fps:.6f}", "-i", str(video), "-frames:v", str(last - first + 1),
               "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]
    proc = subprocess.run(command, capture_output=True, timeout=timeout_s)
    if proc.returncode:
        if proc.stderr:
            sys.stderr.write(proc.stderr.decode(errors="replace"))
        raise subprocess.CalledProcessError(proc.returncode, command, proc.stdout, proc.stderr)
    raw = proc.stdout
    size = width * height * 3
    require(len(raw) == size * (last - first + 1), f"decoded {len(raw) // size} of {last - first + 1} frames from {video}")
    span = np.frombuffer(raw, dtype=np.uint8).reshape(-1, height, width, 3)
    return span[[n - first for n in frames]]


def episodes(root):
    import pyarrow.parquet as pq
    keys = ["episode_index", "length", "data/chunk_index", "data/file_index", "dataset_from_index", "dataset_to_index",
            f"videos/{VIDEO}/chunk_index", f"videos/{VIDEO}/file_index", f"videos/{VIDEO}/from_timestamp"]
    rows = []
    for path in sorted((root / "meta/episodes").glob("chunk-*/file-*.parquet")):
        rows += pq.read_table(path, columns=keys).to_pylist()
    return rows


def video_path(root, episode):
    return root / "videos" / VIDEO / f"chunk-{episode[f'videos/{VIDEO}/chunk_index']:03}" / \
        f"file-{episode[f'videos/{VIDEO}/file_index']:03}.mp4"


def data_path(root, episode):
    return root / "data" / f"chunk-{episode['data/chunk_index']:03}" / f"file-{episode['data/file_index']:03}.parquet"


def episode_columns(root, episode, cache):
    import pyarrow.parquet as pq
    path = data_path(root, episode)
    if path not in cache:
        table = pq.read_table(path, columns=["episode_index", "frame_index", *COLUMNS.values()])
        cache.clear()
        cache[path] = {k: table.column(k).to_numpy() for k in ("episode_index", "frame_index")} | \
            {name: np.stack(table.column(column).to_numpy(zero_copy_only=False)) for name, column in COLUMNS.items()}
    data = cache[path]
    rows = np.flatnonzero(data["episode_index"] == episode["episode_index"])
    require(len(rows) == episode["length"] and np.array_equal(data["frame_index"][rows], np.arange(len(rows))),
            f"episode {episode['episode_index']} rows are not its frames in order")
    return {name: data[name][rows] for name in COLUMNS}


def file_sha256(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def episode_windows(episode):
    raw = episode[f"videos/{VIDEO}/from_timestamp"]
    require(isinstance(raw, (int, float)) and not isinstance(raw, bool) and math.isfinite(raw) and raw >= 0,
            "episode video start is not a non-negative finite timestamp")
    frames_f = raw * FPS
    start_frame = round(frames_f)
    require(abs(frames_f - start_frame) < 1e-4, "episode video start is not on a frame")
    for w in cut_windows(episode["length"]):
        yield {"episode_index": episode["episode_index"], "anchor_s": w["anchor_s"], "frames": w["frames"],
               "video_frames": [start_frame + f for f in w["frames"]]}


def make_plan(root, repo, revision, video_files, sha_of_files=True):
    eps = [e for e in episodes(root) if e[f"videos/{VIDEO}/file_index"] < video_files]
    require(eps, "no episodes in the downloaded video files")
    cache, windows, audit = {}, [], []
    for e in eps:
        require(video_path(root, e).is_file(), f"missing {video_path(root, e)}")
        audit.append(dict(episode_index=e["episode_index"], **provenance(episode_columns(root, e, cache))))
        windows.extend(episode_windows(e))
    files = sorted({str(video_path(root, e).relative_to(root)) for e in eps}) + \
        sorted(str(p.relative_to(root)) for p in (root / "data").glob("chunk-*/file-*.parquet"))
    digests = {f: file_sha256(root / f) for f in files} if sha_of_files else {}
    totals = {k: sum(a[k] for a in audit) for k in ("frames", "position_equals_target", "z_equals_commanded_height",
                                                   "quaternion_equals_imu")}
    return dict(
        schema=SCHEMA, bead="frob-kitchen-badas-unitree-g1-real-video-ik5nq", reality="no-claim",
        status="external-data evaluation of the partner's model; not robot Reality or Parity",
        dataset=dict(repo=repo, revision=revision, license="apache-2.0", video=VIDEO, fps=FPS, size=[WIDTH, HEIGHT],
                     episodes=[e["episode_index"] for e in eps], file_sha256=digests),
        provenance=dict(rule=("root position = teleop target bit for bit and z = commanded height: translation is the "
                              "command, not a measurement; root quaternion = IMU; joints measured"),
                        totals=totals, max_integrated_command_error_m=max(a["integrated_command_max_error_m"] for a in audit),
                        max_yaw_rate_command_minus_gyro=max(a["yaw_rate_command_minus_gyro_max"] for a in audit),
                        episodes=audit),
        selection=dict(rule=("Every episode in the downloaded head-left video files. Anchors (last input frame) at 2.0 s "
                             "+ 8.5 s k while 6.4 s of recorded future follow; 16 inputs at 8 Hz, nearest video frame "
                             "(round half up). Every window is scored; none is dropped."), windows=windows),
        presentations={k: ("badas3 generic: no intrinsics; 16:9 canvas from the frame width (also any pinhole >= 79.6 deg)"
                           if v is None else f"badas3 lens-matched pinhole, horizontal FOV {v:g} deg")
                       for k, v in PRESENTATIONS.items()},
        primary_presentation="generic",
        metrics=dict(
            a="heading: |BADAS selected-path heading - measured IMU yaw change|, final (6.4 s) and mean over 64 steps; "
              "baseline constant measured yaw rate; secondary: torso yaw (IMU + measured waist yaw)",
            b="translation (command, not measurement): BADAS selected path against the commanded root path, mean and "
              "final displacement error; baseline constant body twist from the commanded path and measured yaw rate; "
              "BADAS speed input = |dxy| / 0.1 s of the commanded path (BADAS's v0 definition)",
            c="risk head: collision_risk quantiles on these windows against the constant-twist batch's simulated "
              "kitchen windows; AUC = P(real window risk > sim window risk)",
            tests="per metric: wins, losses, exact two-sided sign test, Clopper-Pearson 95% win-rate interval, medians, "
                  "per motion stratum of the labelled future"),
        kill_gate="If no presentation gives usable forecasts, stop at a qualitative report of the risk head on real footage.")


def load_plan(path, digest):
    data = Path(path).read_bytes()
    require(hashlib.sha256(data).hexdigest() == digest, f"{path} does not match the pre-registered SHA-256 {digest}")
    try:
        plan = json.loads(data)
    except json.JSONDecodeError as exc:
        raise ValueError(f"{path} is not JSON: {exc}") from exc
    require(isinstance(plan, dict) and plan.get("schema") == SCHEMA, "not a G1 WBT BADAS plan")
    return plan


def read_rows(path):
    """Score rows of a JSONL file; a line that is not JSON is refused with its number."""
    rows = []
    for number, line in enumerate(Path(path).read_text().splitlines(), start=1):
        if line.strip():
            try:
                rows.append(json.loads(line))
            except json.JSONDecodeError as exc:
                raise ValueError(f"{path}:{number}: {exc}") from exc
    return rows


def verify_episodes(plan, root, eps):
    """Check the local episode offsets and the bytes actually used for labels and images."""
    selected = [eps[i] for i in plan["dataset"]["episodes"]]
    require([w for e in selected for w in episode_windows(e)] == plan["selection"]["windows"],
            "episode frame selection differs from the plan")
    paths = {path for e in selected for path in (data_path(root, e), video_path(root, e))}
    for path in sorted(paths):
        key = str(path.relative_to(root))
        expected = plan["dataset"]["file_sha256"].get(key)
        require(expected and file_sha256(path) == expected, f"dataset file differs from the plan: {key}")


def _is_finite_real(value):
    return (
        isinstance(value, (int, float, np.integer, np.floating))
        and not isinstance(value, (bool, np.bool_))
        and math.isfinite(float(value))
    )


def _valid_probability(value):
    return _is_finite_real(value) and 0 <= float(value) <= 1


def scored_windows(plan, digest, rows, checkpoint):
    """Use the same window identity for interrupted runs and for scoring."""
    windows = plan["selection"]["windows"]
    planned = {(w["episode_index"], w["anchor_s"]): w["video_frames"] for w in windows}
    require(len(planned) == len(windows), "duplicate planned window")
    require(set(plan["presentations"]) == set(PRESENTATIONS), "camera presentations differ from the plan")
    done = set()
    for r in rows:
        require(r["record"] == "window" and r["plan_sha256"] == digest, "scores from another plan")
        require(r["checkpoint_sha256"] == checkpoint, "scores from another checkpoint")
        key = (r["episode_index"], r["anchor_s"])
        require(key in planned, f"unplanned window {key}")
        require(r["video_frames"] == planned[key], f"wrong video frames for {key}")
        name = r["presentation"]
        require(name in PRESENTATIONS, f"unknown presentation {name}")
        identity = (*key, name)
        require(identity not in done, f"duplicate score for {identity}")
        risk = r["collision_risk"]
        trans_risk = r["translation"]["collision_risk"]
        require(
            _valid_probability(risk) and _valid_probability(trans_risk) and float(risk) == float(trans_risk),
            f"invalid risk for {identity}",
        )
        done.add(identity)
    return done


def run(plan, digest, root, model_dir, device, out, scratch):
    checkpoint = file_sha256(model_dir / "model.safetensors")
    done = scored_windows(plan, digest, read_rows(out) if out.exists() else [], checkpoint)
    if len(done) == len(plan["selection"]["windows"]) * len(PRESENTATIONS):
        return
    eps = {e["episode_index"]: e for e in episodes(root)}
    verify_episodes(plan, root, eps)
    from badas3 import BADAS3Config, BADAS3VideoProcessor
    from badas3.profile import SourceProfile
    from nexar_wm_client import WorkerClient
    processor = BADAS3VideoProcessor(config=BADAS3Config.from_pretrained(str(model_dir), local_files_only=True))
    profiles = {k: SourceProfile.from_camera(name=k, width=WIDTH, height=HEIGHT, **({} if v is None else {"hfov_deg": v}))
                for k, v in PRESENTATIONS.items()}
    cache = {}
    with tempfile.TemporaryDirectory(dir=scratch, prefix="g1-wbt-badas-") as private, out.open("a") as sink, \
            WorkerClient(model_dir=model_dir, scratch_dir=private, device=device, timeout_s=120) as client:
        client.request("describe", "model")
        for i, w in enumerate(plan["selection"]["windows"]):
            if all((w["episode_index"], w["anchor_s"], k) in done for k in PRESENTATIONS):
                continue
            e = eps[w["episode_index"]]
            columns = episode_columns(root, e, cache)
            labels = window_labels(columns["pose"][:, :2], np.unwrap(yaw_of(columns["imu"])), columns["waist"][:, 0],
                                   w["anchor_s"])
            frames = decode(video_path(root, e), w["video_frames"])
            motion = eye.motion_profile(labels["future"])
            speed = float(np.float32(labels["v0"]))
            for name, profile in profiles.items():
                if (w["episode_index"], w["anchor_s"], name) in done:
                    continue
                tensor = processor(frames, return_tensors="pt", profile=profile)["pixel_values_videos"].numpy()
                key = f"g{i}{name.replace('-', '')}"
                result = client.request("infer", key, inputs=[client.stage_array(key + ".npy", tensor)],
                                        params={"init": "pretrained", "init_seed": "0", "seed": "1", "tap_layers": [],
                                                "sensor_speed_mps": speed}, output_quota_bytes=4 * 1024**2)
                translation = eye.score(result, speed, labels["path"], labels["twist"])
                selected = np.asarray(result["trajectory_xy"], dtype=np.float64)[translation["selected_mode"]]
                headings = path_headings(selected)
                row = dict(record="window", plan_sha256=digest, checkpoint_sha256=checkpoint, presentation=name,
                           episode_index=w["episode_index"], anchor_s=w["anchor_s"], video_frames=w["video_frames"],
                           translation_label="command, not measurement", **motion,
                           translation=translation, heading=heading_scores(headings, labels["twist"][2], labels["turn"]),
                           torso_heading=heading_scores(headings, labels["torso_wz"], labels["torso_turn"]),
                           measured_final_turn_rad=float(labels["turn"][-1]),
                           predicted_final_heading_rad=float(headings[-1]),
                           collision_risk=translation["collision_risk"])
                sink.write(json.dumps(row, allow_nan=False) + "\n")
                sink.flush()


def auc(real, sim):
    """P(a real window's risk > a simulated window's), ties counting half (the Mann-Whitney AUC)."""
    real_seq, sim_seq = list(real), list(sim)
    require(len(real_seq) and len(sim_seq), "expected both risk samples")
    require(all(_is_finite_real(v) for v in real_seq), "non-finite or non-numeric real risk sample")
    require(all(_is_finite_real(v) for v in sim_seq), "non-finite or non-numeric simulated risk sample")
    real_arr = np.asarray(real_seq, dtype=np.float64)
    sim_arr = np.asarray(sim_seq, dtype=np.float64)
    greater = (real_arr[:, None] > sim_arr[None, :]).sum() + .5 * (real_arr[:, None] == sim_arr[None, :]).sum()
    return float(greater / (len(real_arr) * len(sim_arr)))


def quantiles(values):
    seq = list(values)
    require(len(seq) > 0, "expected non-empty sample for quantiles")
    require(all(_is_finite_real(v) for v in seq), "non-finite or non-numeric value in quantiles")
    v = np.asarray(seq, dtype=np.float64)
    return dict(n=int(len(v)), mean=float(v.mean()), **{f"q{int(q * 100):02}": float(np.quantile(v, q))
                                                         for q in (0, .1, .25, .5, .75, .9, 1)})


def report(plan, digest, rows, sim_rows):
    require(rows, "no G1 scores")
    checkpoint = rows[0]["checkpoint_sha256"]
    done = scored_windows(plan, digest, rows, checkpoint)
    planned = len(plan["selection"]["windows"])
    missing = {name: planned - sum(p == name for _, _, p in done) for name in PRESENTATIONS}
    # A file passed twice otherwise reweights its clips in every risk quantile and AUC.
    seen, sim_risk = set(), []
    for r in sim_rows:
        require(r["checkpoint_sha256"] == checkpoint, "simulated windows from another checkpoint")
        key = r["record_sha256"]
        require(key not in seen, f"duplicate simulated window {key}")
        seen.add(key)
        require(_valid_probability(r["collision_risk"]), f"invalid simulated risk for {key}")
        sim_risk.append(float(r["collision_risk"]))
    out = dict(schema="frankenrobotics.kitchen.g1-wbt-badas-report.v1", reality="no-claim", status=plan["status"],
               plan_sha256=digest, dataset=plan["dataset"]["repo"], revision=plan["dataset"]["revision"],
               checkpoint_sha256=checkpoint, episodes=plan["dataset"]["episodes"],
               primary_presentation=plan["primary_presentation"], intrinsics=plan["presentations"],
               coverage={"real_complete": not any(missing.values()), "missing_by_presentation": missing,
                         "real_scores": len(done), "simulated_windows": len(sim_risk)},
               provenance={**plan["provenance"]["totals"], "rule": plan["provenance"]["rule"],
                           "max_integrated_command_error_m": plan["provenance"]["max_integrated_command_error_m"]},
               planned_windows=planned, presentations={})
    for name in PRESENTATIONS:
        group = [r for r in rows if r["presentation"] == name]
        if not group:
            continue
        strata = {}
        for r in group:
            strata.setdefault(r["motion_stratum"], []).append(r)
        risk = [r["collision_risk"] for r in group]
        out["presentations"][name] = dict(
            windows=len(group), strata={k: len(v) for k, v in sorted(strata.items())},
            units=dict(a="rad (the summaries' *_error_m fields hold heading errors in radians)", b="m", c="probability"),
            a_heading_vs_imu_yaw=eye.summarize([{**r["heading"], "motion_stratum": r["motion_stratum"]} for r in group]),
            a_torso_heading=eye.summarize([{**r["torso_heading"], "motion_stratum": r["motion_stratum"]} for r in group]),
            b_translation_vs_command=eye.summarize([{**r["translation"], "motion_stratum": r["motion_stratum"]}
                                                    for r in group]),
            c_risk=dict(real=quantiles(risk), sim=quantiles(sim_risk) if sim_risk else None,
                        auc_real_above_sim=auc(risk, sim_risk) if sim_risk else None),
            speed_head_mps=quantiles([r["translation"]["speed_head_mps"] for r in group]),
            commanded_speed_mps=quantiles([r["translation"]["sensor_speed_mps"] for r in group]),
            exploratory_no_motion=no_motion_reference(group))
    return out


def no_motion_reference(group):
    """Exploratory, not pre-registered: BADAS against forecasting no motion and no turn, and the size of its forecast.

    Constant twist extrapolates a teleop command that changes every few tenths of a second; a forecast of standing
    still shows whether beating it says anything about BADAS."""
    # Only the final-error comparison is reported: the endpoint of standing still is the origin.
    translation = [{**r["translation"], "constant_body_twist_final_displacement_error_m":
                    math.hypot(*r["translation"]["actual_endpoint_forward_left_m"])} for r in group]
    heading = [{**r["heading"], "constant_body_twist_final_displacement_error_m": abs(r["measured_final_turn_rad"])}
               for r in group]
    final_t = eye.summarize(translation)["final"]
    final_h = eye.summarize(heading)["final"]
    return dict(note="exploratory, not pre-registered: the baseline here is 'no motion' (endpoint at the origin, no turn)",
                translation_final_vs_no_motion=final_t, heading_final_vs_no_turn=final_h,
                badas_endpoint_m=quantiles([math.hypot(*r["translation"]["predicted_endpoint_forward_left_m"]) for r in group]),
                badas_final_heading_abs_rad=quantiles([abs(r["predicted_final_heading_rad"]) for r in group]),
                measured_final_turn_abs_rad=quantiles([abs(r["measured_final_turn_rad"]) for r in group]))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("plan")
    p.add_argument("--dataset", type=Path, required=True, help="the downloaded dataset revision")
    p.add_argument("--repo", required=True)
    p.add_argument("--revision", required=True)
    p.add_argument("--video-files", type=int, default=2, help="head-left video files downloaded (file-000 ...)")
    p.add_argument("--out", type=Path, required=True)
    r = sub.add_parser("run")
    r.add_argument("--dataset", type=Path, required=True)
    r.add_argument("--model-dir", type=Path, required=True)
    r.add_argument("--device", default="mps")
    r.add_argument("--scratch-dir", type=Path, required=True)
    q = sub.add_parser("report")
    q.add_argument("--sim-scores", type=Path, nargs="*", default=[], help="constant-twist batch score JSONL files")
    q.add_argument("--report-out", type=Path, required=True)
    for s in (r, q):
        s.add_argument("--plan", type=Path, required=True)
        s.add_argument("--plan-sha256", required=True)
        s.add_argument("--scores", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.command == "plan":
            require(not args.out.exists(), f"{args.out} exists; a plan is written once")
            plan = make_plan(args.dataset, args.repo, args.revision, args.video_files)
            data = json.dumps(plan, indent=1, sort_keys=True, allow_nan=False) + "\n"
            args.out.write_text(data)
            print(json.dumps({"plan": str(args.out), "plan_sha256": hashlib.sha256(data.encode()).hexdigest(),
                              "windows": len(plan["selection"]["windows"]), "provenance": plan["provenance"]["totals"]}))
            return
        plan = load_plan(args.plan, args.plan_sha256)
        if args.command == "run":
            sys.path.insert(0, str(HERE.parents[1] / "scripts/workers"))
            run(plan, args.plan_sha256, args.dataset, args.model_dir, args.device, args.scores, args.scratch_dir)
            return
        rows = read_rows(args.scores)
        sim = eye.scored(args.sim_scores) if args.sim_scores else []
        result = report(plan, args.plan_sha256, rows, sim)
        if not result["coverage"]["real_complete"]:
            print("Incomplete video evaluation, missing scores " +
                  json.dumps(result["coverage"]["missing_by_presentation"]), file=sys.stderr)
        args.report_out.write_text(json.dumps(result, indent=1, allow_nan=False) + "\n")
        print(json.dumps({name: dict(windows=v["windows"], heading_final=v["a_heading_vs_imu_yaw"]["final"],
                                     translation_final=v["b_translation_vs_command"]["final"], risk=v["c_risk"])
                          for name, v in result["presentations"].items()}, indent=1))
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as exc:
        parser.exit(1, f"g1_wbt_badas: {exc}\n")


if __name__ == "__main__":
    main()

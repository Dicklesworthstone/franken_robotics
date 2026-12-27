"""Score a BADAS3 robot-eye forecast against subsequent accepted kitchen motion."""

import argparse
import base64
import hashlib
import itertools
import json
import math
import re
import sys
import tempfile
from pathlib import Path
from typing import NamedTuple

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts/workers"))
from nexar_wm_client import ClientError, WorkerClient
from nexar_wm_interventions import _bad_constant, _json_object
from nexar_wm_paired_replay import scalar

RGB_BYTES = 256 * 256 * 3
MAX_ROW = 6 * 1024**2
MAX_CLIPS = 32
STEPS = 64
DT = 0.1
HORIZON = STEPS * DT
# A paired difference this small (metres) is a tie and leaves the sign test.
TIE_M = 1e-9
# Motion strata of the observed 6.4 s future, fixed before any batch is scored. Lateral travel is the
# sideways component of each 0.1 s step in the body frame at that step; BADAS's unicycle head cannot
# represent it. Turning is the largest absolute heading change reached within the horizon.
STRATA = dict(lateral_travel_m=0.15, lateral_share=0.25, turn_rad=0.35, stationary_path_m=0.20,
              order="lateral, turning, stationary, straight")


class Clip(NamedTuple):
    pixels: np.ndarray
    speed: float
    actual_xy: np.ndarray
    twist: tuple
    identity: dict
    motion: dict


def require(ok, message):
    if not ok:
        raise ValueError(message)


def integer(value):
    require(type(value) is int and 0 <= value <= 2**53 - 1, "expected a nonnegative integer")
    return value


def close(left, right, tolerance=1e-7):
    return math.isclose(scalar(left), scalar(right), abs_tol=tolerance, rel_tol=0)


def finite_array(values, shape):
    array = np.asarray(values, dtype=object)
    require(array.shape == shape and all(type(v) in (int, float) and math.isfinite(v) for v in array.flat),
            f"expected finite numbers with shape {shape}")
    return array.astype(np.float64)


def world_boundary(seconds):
    # Match kitchen/world_clock.ts, including ties at half of a 4 ms period.
    return math.floor((seconds + 1e-10) * 250 + .5) / 250


def label_specification(row, labels):
    # Historical clips have either no specification or one per exposure only.
    if "label_spec" not in row and all("label_spec" not in label for label in labels):
        return None
    spec = row.get("label_spec", labels[0].get("label_spec"))
    require(isinstance(spec, dict) and isinstance(spec.get("id"), str) and
            re.fullmatch(r"kitchen-safety-labels/[1-9][0-9]*", spec["id"]) and
            isinstance(spec.get("b3"), str) and re.fullmatch(r"[0-9a-f]{64}", spec["b3"]),
            "invalid safety label specification")
    require(all(label.get("label_spec") == spec for label in labels),
            "safety label specification missing or changed during clip")
    return dict(id=spec["id"], b3=spec["b3"])


def load_clip(row):
    require(row["schema"] == "frankenrobotics.kitchen.eye-trajectory.v1", "unknown recorder schema")
    robot, generation = row["robot_id"], integer(row["generation"])
    require(isinstance(robot, str) and robot.strip() and len(robot) <= 128, "invalid robot identity")
    source, video, world = row["source"], row["input"], row["world_safety"]
    require(integer(source["generation"]) == generation and world["source"] == "frankensim-world"
            and world["frame"] == "forward-left-yaw at each input exposure", "wrong camera or native path frame")
    require(video["format"] == "rgb8-top-down-row-major-base64" and
            (video["width"], video["height"], video["fps"]) == (256, 256, 8), "expected 256x256 RGB at 8 Hz")
    require(close(world["trajectory_dt_s"], DT) and close(world["horizon_s"], HORIZON) and
            close(world["camera_tick_dt_s"], 1/32), "wrong native horizon or capture clock")
    frames, labels = video["frames"], world["frames"]
    require(isinstance(frames, list) and isinstance(labels, list) and len(frames) == len(labels) == 16,
            "expected 16 matched RGB and world exposures")
    pixels = np.empty((16, 256, 256, 3), dtype=np.uint8)
    physics = source.get("world_physics")
    motion_known = "moving_box_support" in world
    if physics is not None or "fixture_geometry" in world or "world_thread" in world or motion_known:
        require(isinstance(physics, dict) and physics.get("solver") == "frankensim-world" and
                physics.get("thread") == world.get("world_thread") == "page" and
                physics.get("fixture_geometry") == world.get("fixture_geometry") in ("cad-twins", "fixture-boxes"),
                "camera and world physics provenance differ")
        require(("moving_box_support" in physics) == motion_known, "incomplete moving fixture support")
        if motion_known:
            support = world["moving_box_support"]
            require(isinstance(support, bool) and physics["moving_box_support"] is support,
                    "inconsistent moving fixture support")
        if motion_known or "world_sha256" in physics:
            digest = physics.get("world_sha256")
            require(isinstance(digest, str) and len(digest) == 64 and all(c in "0123456789abcdef" for c in digest),
                    "invalid world WASM digest")
    # Historical recordings carry the simulator's accepted speed implicitly.
    speed_source = source.get("speed_source", "ground-truth")
    speed_keys = ("speed_estimator", "speed_noise_std_mps", "speed_noise_seed")
    if speed_source == "odometry":
        member = source.get("patrol_world")
        seed = member.get("seed") if isinstance(member, dict) else None
        require(source.get("speed_estimator") == "stance-foot" and
                scalar(source.get("speed_noise_std_mps")) >= 0 and
                integer(source.get("speed_noise_seed")) == (0 if seed is None else seed) <= 2**32 - 1,
                "invalid world odometry provenance")
    else:
        require(speed_source == "ground-truth" and not any(k in source for k in speed_keys),
                "invalid ground-truth speed provenance")
    readings = []
    require(all(isinstance(label, dict) for label in labels), "expected world readings")
    spec = label_specification(row, labels)
    peak = "contact_peak_n" in labels[0]
    sampled = "contact_n" in labels[0]
    integrated = "contact_impulse_ns" in labels[0]
    require((not motion_known or integrated) and (not integrated or peak) and (not peak or sampled),
            "incomplete bumper readings")
    clock = labels[0].get("world_clock", "fixed")
    require(clock == "rounded-4ms" or "world_clock" not in labels[0], "unsupported world clock")
    previous = None
    for index, (frame, label) in enumerate(zip(frames, labels)):
        tick, time = integer(frame["exposure_tick"]), scalar(frame["capture_time_s"])
        build = integer(label["world_build"])
        native_time, native_step = scalar(label["t"]), scalar(label["reading_dt_s"])
        require(label["robot_id"] == robot and integer(label["generation"]) == generation and
                integer(label["exposure_tick"]) == tick and close(label["capture_time_s"], time) and
                build > 0 and time >= 0 and native_time >= 0, "mismatched robot, generation, tick, time or world")
        if physics is not None:
            require(label.get("fixture_geometry") == world["fixture_geometry"], "fixture geometry changed")
        require(("moving_box_support" in label) == motion_known and
                (not motion_known or label["moving_box_support"] is world["moving_box_support"]),
                "moving fixture support changed during clip")
        require(("contact_peak_n" in label) == peak and ("contact_n" in label) == sampled and
                ("contact_impulse_ns" in label) == integrated and ("substep_s" in label) == integrated,
                "bumper sampling changed during clip")
        if sampled:
            last = scalar(label["contact_n"])
            require(last >= 0 and (not peak or scalar(label["contact_peak_n"]) >= last), "invalid bumper force")
        if integrated:
            require(scalar(label["contact_impulse_ns"]) >= 0 and 0 < scalar(label["substep_s"]) <= native_step,
                    "invalid bumper impulse or substep")
        require(("world_clock" not in label if clock == "fixed" else label.get("world_clock") == clock),
                "world clock changed during clip")
        through = scalar(label["through_s"])
        delta_ticks = integer(label["through_tick"]) - tick
        elapsed = scalar(label["through_world_s"]) - native_time
        if clock == "rounded-4ms":
            end = world_boundary(through)
            require(close(native_step, end - world_boundary(through-1/32), 1e-9), "wrong final physics step")
            expected = end - world_boundary(time)
        else:
            require(abs(native_step - 1/32) <= .002000001, "unsupported native mechanics step")
            expected = delta_ticks * native_step
        if previous is not None:
            old_tick, old_time, old_native, old_build, old_step = previous
            if clock == "rounded-4ms":
                gap = world_boundary(time) - world_boundary(old_time)
            else:
                require(close(native_step, old_step, 1e-9), "fixed world step changed")
                gap = 4 * native_step
            require(tick == old_tick + 4 and close(time - old_time, .125) and build == old_build and
                    close(native_time - old_native, gap), "discontinuous camera or native world")
        require(HORIZON - 1e-9 <= elapsed < HORIZON + native_step - 1e-9 and
                close(elapsed, expected) and close(through - time, delta_ticks/32, 1e-9),
                "incomplete or misaligned native future")
        truth = finite_array(label["future"], (STEPS, 3))
        twist = tuple(scalar(label[key]) for key in ("vx", "vy", "wz"))
        speed = scalar(frame["sensor_speed_mps"])
        actual_speed = math.hypot(*twist[:2])
        require(speed >= 0 and math.isfinite(actual_speed) and
                (speed_source == "odometry" or close(speed, actual_speed, 1e-6)), "exposure odometry mismatch")
        readings.append(dict(exposure_tick=tick, sensor_mps=speed, truth_mps=actual_speed, error_mps=speed-actual_speed))
        rgb = frame["rgb_base64"]
        require(isinstance(rgb, str) and len(rgb) == RGB_BYTES * 4 // 3, "truncated RGB exposure")
        data = base64.b64decode(rgb, validate=True)
        require(len(data) == RGB_BYTES, "truncated RGB exposure")
        pixels[index] = np.frombuffer(data, dtype=np.uint8).reshape(256, 256, 3)
        previous = tick, time, native_time, build, native_step
    origin = row["label"]["origin"]
    require(integer(origin["exposure_tick"]) == tick and close(origin["capture_time_s"], time) and
            all(close(origin[a], label[b]) for a, b in (("x_m", "x"), ("y_m", "y"), ("yaw_rad", "yaw"))),
            "label origin differs from the final camera exposure")
    identity = dict(robot_id=robot, generation=generation, world_build=build, exposure_tick=tick,
                    capture_time_s=time, native_time_s=native_time, world_clock=clock, speed_source=speed_source,
                    speed_readings=readings, speed_error_mps=readings[-1]["error_mps"],
                    speed_mae_mps=math.fsum(abs(r["error_mps"])/len(readings) for r in readings))
    if spec is not None:
        identity["label_spec"] = spec
    if speed_source == "odometry":
        identity.update({key: source[key] for key in speed_keys})
    if physics is not None:
        identity.update({key: physics[key] for key in ("fixture_geometry", "world_sha256", "moving_box_support")
                         if key in physics})
    if sampled:
        identity["bumper"] = "substep-peak" if peak else "outer-sample"
    member = source.get("patrol_world")
    if member is not None:
        require(isinstance(member, dict) and (member.get("seed") is None or integer(member["seed"]) <= 2**32 - 1) and
                isinstance(member.get("family_sha256"), str) and len(member["family_sha256"]) == 64,
                "invalid patrol family provenance")
        identity.update(patrol_seed=member.get("seed"), patrol_family_sha256=member["family_sha256"],
                        active_hazards=member.get("active_hazards", []))
    return Clip(pixels, speed, truth[:, :2], twist, identity, motion_profile(truth))


def motion_profile(future):
    """Path length, body-frame lateral travel, largest turn and stratum of a 64 x [forward, left, yaw] path."""
    future = np.asarray(future, dtype=np.float64)
    points = np.vstack((np.zeros((1, 2)), future[:, :2]))
    yaw = np.concatenate(([0.], future[:, 2]))
    step = np.diff(points, axis=0)
    heading = .5 * (yaw[:-1] + yaw[1:])
    lateral = np.abs(-np.sin(heading) * step[:, 0] + np.cos(heading) * step[:, 1]).sum()
    path = np.linalg.norm(step, axis=1).sum()
    turn = np.abs(yaw).max()
    if lateral >= STRATA["lateral_travel_m"] and lateral >= STRATA["lateral_share"] * path:
        stratum = "lateral"
    elif turn >= STRATA["turn_rad"]:
        stratum = "turning"
    elif path < STRATA["stationary_path_m"]:
        stratum = "stationary"
    else:
        stratum = "straight"
    return dict(motion_stratum=stratum, future_path_length_m=float(path), future_body_lateral_travel_m=float(lateral),
                future_max_abs_turn_rad=float(turn), future_final_turn_rad=float(yaw[-1]))


def forecast(client, processor, pixels, speed, key):
    """The checkpoint receives the RGB input window and its latest measured speed."""
    tensor = processor(pixels, return_tensors="pt")["pixel_values_videos"].numpy()
    return client.request("infer", key, inputs=[client.stage_array(key + ".npy", tensor)],
                          params={"init": "pretrained", "init_seed": "0", "seed": "1",
                                  "tap_layers": [], "sensor_speed_mps": speed},
                          output_quota_bytes=4 * 1024**2)


def constant_body_twist(twist):
    """Extrapolate the final accepted body velocity over the same native path as BADAS."""
    vx, vy, wz = twist
    t = np.arange(1, STEPS + 1) * DT
    # Integrals of cos(wt) and sin(wt), including their zero-angular-speed limits.
    si = t * np.sinc(wz * t / np.pi)
    co = .5 * wz * t**2 * np.sinc(.5 * wz * t / np.pi)**2
    return np.column_stack((si * vx - co * vy, co * vx + si * vy))


def score(result, speed, truth, twist):
    require(result["model_mode"] == "badas3" and result["initialization"] == {"mode": "pretrained"}
            and result["speed_source"] == "sensor" and close(result["speed_mps"], speed, 1e-6)
            and close(result["trajectory_dt_s"], DT), "expected pretrained BADAS3 at native rate with measured speed")
    mode = integer(result["trajectory_best_mode"])
    paths = finite_array(result["trajectory_xy"], (6, STEPS, 2))
    require(mode < len(paths), "invalid selected native mode")
    errors = np.linalg.norm(paths - truth, axis=2)
    means = errors.mean(axis=1)
    oracle = int(np.argmin(means))
    baseline = constant_body_twist(twist)
    baseline_errors = np.linalg.norm(baseline - truth, axis=1)
    probabilities = finite_array(result["trajectory_mode_probs"], (6,))
    risk = scalar(result["collision_risk"])
    logit = scalar(result["risk_logit"])
    speed_head = scalar(result["speed_head_mps"])
    require(0 <= risk <= 1 and speed_head >= 0, "invalid collision risk or speed head")
    out = dict(native_horizon_s=HORIZON, trajectory_dt_s=DT, sensor_speed_mps=speed, selected_mode=mode,
               selected_mean_displacement_error_m=float(means[mode]), selected_final_displacement_error_m=float(errors[mode, -1]),
               hindsight_min_mean_error_mode=oracle, hindsight_min_mean_displacement_error_m=float(means[oracle]),
               constant_body_twist_mean_displacement_error_m=float(baseline_errors.mean()),
               constant_body_twist_final_displacement_error_m=float(baseline_errors[-1]),
               actual_endpoint_forward_left_m=truth[-1].tolist(), predicted_endpoint_forward_left_m=paths[mode, -1].tolist(),
               constant_body_twist_endpoint_forward_left_m=baseline[-1].tolist(),
               predicted_final_heading_rad=final_heading(paths[mode]), constant_body_twist_final_turn_rad=twist[2] * HORIZON,
               selected_mode_probability=float(probabilities[mode]), collision_risk=risk, risk_logit=logit,
               speed_head_mps=speed_head)
    return {**out, **paired(out)}


def compare_speed(estimate, reference):
    """Same pixels, exposure and future. Only the last scalar speed input changes."""
    metric = "selected_mean_displacement_error_m"
    delta = estimate[metric] - reference[metric]
    return dict(truth_speed_mps=reference["sensor_speed_mps"], truth_selected_mode=reference["selected_mode"],
                truth_selected_mean_displacement_error_m=reference[metric],
                truth_selected_final_displacement_error_m=reference["selected_final_displacement_error_m"],
                truth_collision_risk=reference["collision_risk"], selected_mean_error_change_m=delta,
                selected_mean_error_change_fraction=delta/reference[metric] if reference[metric] else None)


def final_heading(path):
    """Unwrapped heading of a forward/left path's last moving 0.1 s step [rad]; 0 if it never moves."""
    steps = np.diff(np.vstack((np.zeros((1, 2)), path)), axis=0)
    moving = steps[np.linalg.norm(steps, axis=1) > 1e-4]
    return float(np.unwrap(np.arctan2(moving[:, 1], moving[:, 0]))[-1]) if len(moving) else 0.


def paired(row):
    """BADAS's selected mode against constant body twist on one window: error difference and outcome."""
    out = {}
    for metric in ("mean", "final"):
        difference = (scalar(row[f"selected_{metric}_displacement_error_m"]) -
                      scalar(row[f"constant_body_twist_{metric}_displacement_error_m"]))
        out[f"{metric}_error_minus_constant_twist_m"] = difference
        out[f"badas_vs_constant_twist_{metric}"] = "tie" if abs(difference) <= TIE_M else "win" if difference < 0 else "loss"
    return out


def _betainc_cf(a, b, x):
    """Modified Lentz continued fraction for I_x(a, b) where x < (a + 1) / (a + b + 2)."""
    qab, qap, qam = a + b, a + 1., a - 1.
    tiny = 1e-300
    c = 1.
    d = 1. - qab * x / qap
    if abs(d) < tiny:
        d = tiny
    d = 1. / d
    h = d
    for m in range(1, 2000):
        m2 = 2 * m
        aa = m * (b - m) * x / ((qam + m2) * (a + m2))
        d = 1. + aa * d
        if abs(d) < tiny:
            d = tiny
        c = 1. + aa / c
        if abs(c) < tiny:
            c = tiny
        d = 1. / d
        h *= d * c
        aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2))
        d = 1. + aa * d
        if abs(d) < tiny:
            d = tiny
        c = 1. + aa / c
        if abs(c) < tiny:
            c = tiny
        d = 1. / d
        delta = d * c
        h *= delta
        if abs(delta - 1.) <= 1e-15:
            break
    return h


def _regularized_beta(a, b, x):
    """Regularized incomplete beta function I_x(a, b) via log-gamma + Lentz CF (no int->float overflow)."""
    if x <= 0.:
        return 0.
    if x >= 1.:
        return 1.
    log_bt = (math.lgamma(a + b) - math.lgamma(a) - math.lgamma(b)
              + a * math.log(x) + b * math.log1p(-x))
    if x < (a + 1.) / (a + b + 2.):
        return min(1., max(0., math.exp(log_bt) * _betainc_cf(a, b, x) / a))
    return min(1., max(0., 1. - math.exp(log_bt) * _betainc_cf(b, a, 1. - x) / b))


def sign_test(wins, losses):
    """Exact two-sided binomial sign test of wins against losses at p = 1/2 (ties excluded)."""
    n = integer(wins) + integer(losses)
    if n == 0:
        return 1.
    k = min(wins, losses)
    if n <= 1000:
        tail = sum(math.comb(n, j) for j in range(k + 1))
        return min(1., 2 * tail / 2**n)
    # For n > 1000, 2**n overflows float; P(Bin(n, 0.5) <= k) = I_0.5(n - k, k + 1).
    return min(1., 2. * _regularized_beta(float(n - k), float(k + 1), .5))


def clopper_pearson(k, n, alpha=.05):
    """Exact (Clopper-Pearson) two-sided confidence interval for a binomial proportion k / n."""
    alpha = scalar(alpha)
    require(0. < alpha < 1., "expected 0 < alpha < 1")
    require(0 <= integer(k) <= integer(n), "expected 0 <= k <= n")
    if n == 0:
        return [0., 1.]

    # P(Bin(n, p) >= k) = I_p(k, n - k + 1); P(Bin(n, p) <= k) = I_{1-p}(n - k, k + 1).
    def upper_tail(p):
        return _regularized_beta(float(k), float(n - k + 1), p)

    def lower_tail(p):
        return _regularized_beta(float(n - k), float(k + 1), 1. - p)

    def solve(f, increasing):
        lo, hi = 0., 1.
        for _ in range(100):
            mid = .5 * (lo + hi)
            if (f(mid) < alpha / 2) == increasing:
                lo = mid
            else:
                hi = mid
        return .5 * (lo + hi)

    lower = 0. if k == 0 else solve(upper_tail, True)
    upper = 1. if k == n else solve(lower_tail, False)
    return [lower, upper]


def _median(values):
    return float(np.median(values)) if values else None


def _compare(rows, metric):
    outcomes = [paired(r)[f"badas_vs_constant_twist_{metric}"] for r in rows]
    wins, losses, ties = outcomes.count("win"), outcomes.count("loss"), outcomes.count("tie")
    selected = [scalar(r[f"selected_{metric}_displacement_error_m"]) for r in rows]
    baseline = [scalar(r[f"constant_body_twist_{metric}_displacement_error_m"]) for r in rows]
    return dict(wins=wins, losses=losses, ties=ties,
                badas_win_rate=wins / (wins + losses) if wins + losses else None,
                badas_win_rate_ci95=clopper_pearson(wins, wins + losses),
                sign_test_p_two_sided=sign_test(wins, losses),
                median_badas_error_m=_median(selected), median_constant_twist_error_m=_median(baseline),
                median_error_minus_constant_twist_m=_median([a - b for a, b in zip(selected, baseline)]))


def summarize(rows):
    """Pooled and per-stratum BADAS-versus-constant-twist comparison over scored windows."""
    rows = list(rows)
    strata = {}
    for row in rows:
        strata.setdefault(row.get("motion_stratum", "unrecorded"), []).append(row)
    return dict(record="summary", windows=len(rows), tie_m=TIE_M, strata_rule=STRATA,
                mean=_compare(rows, "mean"), final=_compare(rows, "final"),
                strata={name: dict(windows=len(group), mean=_compare(group, "mean"), final=_compare(group, "final"))
                        for name, group in sorted(strata.items())})


def rows(paths):
    count = 0
    for path in paths:
        require(path.is_file(), f"expected a regular JSONL file: {path}")
        with path.open("rb") as handle:
            for line_no, line in enumerate(iter(lambda: handle.readline(MAX_ROW + 1), b""), start=1):
                try:
                    count += 1
                    require(count <= MAX_CLIPS and len(line) <= MAX_ROW, "batch exceeds 32 clips or row exceeds 6 MiB")
                    clip = load_clip(json.loads(line, object_pairs_hook=_json_object, parse_constant=_bad_constant))
                    clip.identity["record_sha256"] = hashlib.sha256(line).hexdigest()
                    yield clip
                except (TypeError, KeyError, ValueError, OverflowError, RecursionError) as exc:
                    raise ValueError(f"{path}:{line_no}: {exc}") from exc
            require(handle.tell() > 0, f"empty recording: {path}")


def scored(paths, limit=100_000):
    """Window records from score JSONL files (summary lines are skipped)."""
    out = []
    for path in paths:
        require(path.is_file(), f"expected a regular score JSONL file: {path}")
        with path.open("rb") as handle:
            for line_no, line in enumerate(iter(lambda: handle.readline(MAX_ROW + 1), b""), start=1):
                try:
                    require(len(line) <= MAX_ROW, "score row exceeds 6 MiB")
                    row = json.loads(line, object_pairs_hook=_json_object, parse_constant=_bad_constant)
                    if row.get("record") == "summary":
                        continue
                    paired(row)
                    out.append(row)
                    require(len(out) <= limit, f"more than {limit} scored windows")
                except (TypeError, KeyError, ValueError, OverflowError, RecursionError, AttributeError) as exc:
                    raise ValueError(f"{path}:{line_no}: {exc}") from exc
    require(out, "no scored windows")
    return out


def report(summary):
    """The summary as the last stdout JSON line, and its pooled comparison in words on stderr."""
    print(json.dumps(summary, allow_nan=False), flush=True)
    for metric in ("final", "mean"):
        c = summary[metric]
        low, high = c["badas_win_rate_ci95"]
        print(f"BADAS vs constant twist, {metric} displacement error, {summary['windows']} windows: "
              f"{c['wins']} wins, {c['losses']} losses, {c['ties']} ties; exact sign test p = {c['sign_test_p_two_sided']:.4g}; "
              f"win rate 95% CI [{low:.3f}, {high:.3f}]; median BADAS {c['median_badas_error_m']:.3f} m, "
              f"constant twist {c['median_constant_twist_error_m']:.3f} m", file=sys.stderr, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog="""From the repository root, record a running kitchen eye (see web/README.md):
  node tools/kitchen_demo/capture_eye_trajectory.mjs --world-safety --robot-id optimus-01 --out eye.jsonl
Use the Python environment with numpy, PyTorch and BADAS3 installed:
  python tools/kitchen_demo/score_eye_trajectory.py --model-dir /path/to/badas3-3.10.0 --device mps eye.jsonl
Writes one JSON score per clip (up to 32 per invocation, 6 MiB per JSONL row).
Selected-mode mean/final Euclidean XY error uses all 64 native 0.1 s intervals in
the final exposure's forward/left frame. The hindsight mode minimizes mean error
using the observed future. Constant body twist uses the final simulator forward,
left and angular velocities. Only sixteen RGBs and the last sensor speed enter BADAS.
Every window line states BADAS's win, loss or tie against constant twist and the
paired error differences, and the run ends with a summary line: wins, losses, an
exact two-sided sign test, the Clopper-Pearson 95% win-rate interval and medians,
pooled and per motion stratum of the observed future (lateral, turning,
stationary, straight). --summarize recomputes that summary from score JSONL.""")
    parser.add_argument("recordings", type=Path, nargs="+", help="kitchen --world-safety JSONL files (score JSONL with --summarize)")
    parser.add_argument("--model-dir", type=Path, help="local released BADAS3 checkpoint directory")
    parser.add_argument("--scratch-dir", type=Path, help="existing parent for temporary worker tensors")
    parser.add_argument("--device", default="cpu", help="cpu, mps or cuda[:N]")
    parser.add_argument("--compare-ground-truth-speed", action="store_true",
                        help="rescore the same odometry clip with the simulator speed, holding the RGBs and future fixed")
    parser.add_argument("--summarize", action="store_true", help="summarize existing score JSONL files without the model")
    args = parser.parse_args()
    try:
        if args.summarize:
            require(not args.compare_ground_truth_speed, "speed comparisons require recordings and a checkpoint")
            report(summarize(scored(args.recordings)))
            return
        require(args.model_dir is not None, "--model-dir is required to score recordings")
        stream = rows(args.recordings)
        clips = itertools.chain((next(stream),), stream)
        from badas3 import BADAS3Config, BADAS3VideoProcessor
        processor = BADAS3VideoProcessor(config=BADAS3Config.from_pretrained(str(args.model_dir), local_files_only=True))
        digest = hashlib.sha256()
        with (args.model_dir / "model.safetensors").open("rb") as weights:
            for chunk in iter(lambda: weights.read(4 * 1024**2), b""):
                digest.update(chunk)
        checkpoint = digest.hexdigest()
        with tempfile.TemporaryDirectory(dir=args.scratch_dir, prefix="kitchen-eye-score-") as private:
            with WorkerClient(model_dir=args.model_dir, scratch_dir=private, device=args.device, timeout_s=120) as client:
                client.request("describe", "model")
                windows = []
                for i, clip in enumerate(clips):
                    if args.compare_ground_truth_speed:
                        require(clip.identity["speed_source"] == "odometry", "speed comparison requires odometry clips")
                    result = forecast(client, processor, clip.pixels, clip.speed, f"eye{i}")
                    metrics = score(result, clip.speed, clip.actual_xy, clip.twist)
                    if args.compare_ground_truth_speed:
                        truth_speed = math.hypot(*clip.twist[:2])
                        reference = forecast(client, processor, clip.pixels, truth_speed, f"truth{i}")
                        metrics["speed_comparison"] = compare_speed(
                            metrics, score(reference, truth_speed, clip.actual_xy, clip.twist))
                    windows.append({"record": "window", **clip.identity, "checkpoint_sha256": checkpoint,
                                    **clip.motion, **metrics})
                    print(json.dumps(windows[-1], allow_nan=False), flush=True)
                report(summarize(windows))
    except (OSError, ImportError, ValueError, TypeError, KeyError, ClientError) as exc:
        parser.exit(1, f"score_eye_trajectory: {exc}\n")


if __name__ == "__main__":
    main()

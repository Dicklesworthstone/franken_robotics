"""Pre-registered batch: BADAS's selected kitchen path against constant body twist over many windows.

  plan     write the window-selection and analysis plan and print its SHA-256 (before anything is scored)
  capture  record each planned arm and robot's eye windows from a running kitchen (capture_eye_trajectory.mjs)
  score    score every captured window with score_eye_trajectory.py, at most 32 per scorer invocation
  report   per arm: N, strata, per-stratum medians, the BADAS win rate with its exact 95% interval, the exact
           sign test, the falsifier verdict and the plan hash; every window is logged to <arm>.windows.jsonl

capture, score and report refuse a plan whose bytes no longer match --plan-sha256.
"""

import argparse
import hashlib
import json
import subprocess
import sys
from pathlib import Path
from urllib.parse import urlencode, urlsplit, urlunsplit

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
from tools.kitchen_demo import score_eye_trajectory as eye  # noqa: E402

SCHEMA = "frankenrobotics.kitchen.badas-baseline-plan.v1"
REPORT_SCHEMA = "frankenrobotics.kitchen.badas-baseline-report.v1"
CHUNK = eye.MAX_CLIPS
ARCHETYPES = ("optimus", "quad-arm", "g1")
ARM_NOTES = {
    "observe": "The nominal SE(3) patrol controller drives; BADAS only observes, so the executed path is independent of it.",
    "apply": ("BADAS's selected mode steers the robot behind the route and shield, as deployed; the executed path partly "
              "follows BADAS's own command, which favours BADAS."),
}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def make_plan(robots, arms, future_frames, checkpoint, site_commit, note=""):
    """arms: [(camera policy, windows per robot)], the first being the primary arm."""
    require(robots and len(set(robots)) == len(robots), "name each robot archetype once")
    require(all(r in ARCHETYPES for r in robots), "robots must be optimus, quad-arm or g1 (the world roster)")
    require(arms and len({a for a, _ in arms}) == len(arms) and all(a in ARM_NOTES for a, _ in arms),
            "arms are distinct camera policies: observe or apply")
    require(all(type(n) is int and 1 <= n <= 1000 for _, n in arms) and 1 <= future_frames <= 128,
            "unsupported window count or stride")
    require(len(checkpoint) == 64 and len(site_commit) >= 7, "name the checkpoint SHA-256 and the kitchen build commit")
    stride = 16 + future_frames
    base = dict(scenario="patrol", renderer="webgl", evaluation="lockstep", cameras="selected", physics="world",
                worldThread="page")
    arm_list = [dict(name=policy, primary=i == 0, windows_per_robot=n, note=ARM_NOTES[policy],
                     query={**base, **({"cameraPolicy": "observe"} if policy == "observe" else {})})
                for i, (policy, n) in enumerate(arms)]
    return dict(
        schema=SCHEMA, bead="frob-kitchen-badas-constant-twist-baseline-nmnxa", reality="no-claim",
        question="Does BADAS's selected 6.4 s path predict the executed kitchen motion better than constant body twist?",
        primary=dict(arm=arms[0][0], metric="final displacement error at 6.4 s, BADAS selected mode minus constant body twist",
                     test="exact two-sided sign test over windows (ties within tie_m excluded)",
                     interval="Clopper-Pearson 95% interval of the BADAS win rate"),
        secondary=["mean displacement error over the 64 native 0.1 s steps, same test",
                   "per-stratum and per-robot medians of both errors and of their difference",
                   "every further arm, reported separately"],
        falsifier=("If BADAS beats constant twist on final error in more than half of the primary arm's windows and the "
                   "95% interval excludes 0.5, the 'no value added' reading of the first six windows was a small-sample "
                   "artefact."),
        selection=dict(
            scenario="patrol", robots=[dict(archetype=r, robot_id=f"{r}-01") for r in robots],
            future_frames=future_frames, stride_frames=stride, stride_s=stride / 8, camera_fps=8, input_frames=16,
            rule=("One kitchen per arm and robot from a fresh page. Windows are the recorder's consecutive 16-frame "
                  f"inputs, each followed by {future_frames} unused camera frames, so window starts are {stride / 8:g} s "
                  "of camera time apart along the patrol route. A camera generation change, world rebuild or exposure "
                  "gap restarts the sequence. Every captured window is scored; none is dropped after capture."),
            arms=arm_list,
            seed_family="not used: frob-kitchen-patrol-seeded-world-family-g1ipr had not landed when this plan was fixed"),
        strata=eye.STRATA, tie_m=eye.TIE_M, horizon_s=eye.HORIZON, trajectory_dt_s=eye.DT,
        checkpoint_sha256=checkpoint, kitchen_build_commit=site_commit, note=note)


def load_plan(path, digest):
    require(sha256(path) == digest, f"{path} does not match the pre-registered SHA-256 {digest}")
    try:
        plan = json.loads(Path(path).read_text())
    except json.JSONDecodeError as exc:
        raise ValueError(f"{path} is not JSON: {exc}") from exc
    require(isinstance(plan, dict) and plan.get("schema") == SCHEMA, "not a BADAS baseline plan")
    return plan


def arm(plan, name):
    found = [a for a in plan["selection"]["arms"] if a["name"] == name]
    require(len(found) == 1, f"the plan has no arm {name}")
    return found[0]


def capture_command(plan, arm_name, robot, url, out, timeout_s, script=HERE / "capture_eye_trajectory.mjs"):
    parts = urlsplit(url)
    require(parts.scheme in ("http", "https") and parts.path.endswith("/kitchen/"), "expected the kitchen URL ending /kitchen/")
    spec = arm(plan, arm_name)
    page = urlunsplit((parts.scheme, parts.netloc, parts.path, urlencode({**spec["query"], "robot": robot["archetype"]}), ""))
    return ["node", str(script), "--world-safety", "--robot-id", robot["robot_id"],
            "--clips", str(spec["windows_per_robot"]), "--future-frames", str(plan["selection"]["future_frames"]),
            "--timeout-s", str(timeout_s), "--url", page, "--out", str(out)]


def chunks(capture, directory, stem):
    """Split a capture into scorer-sized files with the original line bytes (record SHA-256 unchanged)."""
    lines = Path(capture).read_bytes().splitlines(keepends=True)
    require(lines, f"empty capture {capture}")
    paths = []
    for start in range(0, len(lines), CHUNK):
        path, data = Path(directory) / f"{stem}.chunk{start // CHUNK:03}.jsonl", b"".join(lines[start:start + CHUNK])
        if not path.exists():
            path.write_bytes(data)
        require(path.read_bytes() == data, f"{path} differs from its capture")
        paths.append(path)
    return paths


def verdict(final):
    low, high = final["badas_win_rate_ci95"]
    if final["badas_win_rate"] is not None and final["badas_win_rate"] > .5 and low > .5:
        return "falsified: BADAS beats constant twist on final error (95% interval above 0.5)"
    if high < .5:
        return "constant twist beats BADAS on final error (95% interval below 0.5)"
    return "inconclusive: the 95% interval of the BADAS win rate contains 0.5"


def window_log(row, arm_name, plan_digest):
    keys = ("robot_id", "generation", "exposure_tick", "capture_time_s", "native_time_s", "motion_stratum",
            "sensor_speed_mps", "selected_mean_displacement_error_m", "constant_body_twist_mean_displacement_error_m",
            "selected_final_displacement_error_m", "constant_body_twist_final_displacement_error_m",
            "future_path_length_m", "future_body_lateral_travel_m", "future_max_abs_turn_rad", "record_sha256")
    return {"arm": arm_name, "window_id": f"{row['robot_id']}/g{row['generation']}/t{row['exposure_tick']}",
            "first_input_capture_time_s": row["capture_time_s"] - 15 / 8, **{k: row[k] for k in keys},
            **eye.paired(row), "plan_sha256": plan_digest}


def build_report(plan, digest, arm_name, rows):
    require(rows, "no scored windows")
    checkpoint = {r["checkpoint_sha256"] for r in rows}
    require(checkpoint == {plan["checkpoint_sha256"]}, f"scores came from another checkpoint: {sorted(checkpoint)}")
    planned = [r["robot_id"] for r in plan["selection"]["robots"]]
    require({r["robot_id"] for r in rows} <= set(planned), "a scored window belongs to an unplanned robot")
    ids = [(r["robot_id"], r["generation"], r["exposure_tick"]) for r in rows]
    require(len(set(ids)) == len(ids), "a window was scored twice")
    spec, summary = arm(plan, arm_name), eye.summarize(rows)
    per_robot = {robot: eye.summarize([r for r in rows if r["robot_id"] == robot]) for robot in planned
                 if any(r["robot_id"] == robot for r in rows)}
    return dict(schema=REPORT_SCHEMA, reality="no-claim", plan_sha256=digest, arm=arm_name, primary=spec["primary"],
                windows=len(rows), planned_windows=spec["windows_per_robot"] * len(planned),
                checkpoint_sha256=plan["checkpoint_sha256"], kitchen_build_commit=plan["kitchen_build_commit"],
                strata={k: v["windows"] for k, v in summary["strata"].items()},
                verdict=verdict(summary["final"]), pooled=summary, per_robot=per_robot)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("plan")
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--robots", default="optimus,quad-arm,g1")
    p.add_argument("--arms", default="observe:36,apply:12", help="camera policy:windows per robot, primary first")
    p.add_argument("--future-frames", type=int, default=52)
    p.add_argument("--checkpoint-sha256", required=True)
    p.add_argument("--kitchen-build-commit", required=True)
    p.add_argument("--note", default="")
    for name in ("capture", "score", "report"):
        s = sub.add_parser(name)
        s.add_argument("--plan", type=Path, required=True)
        s.add_argument("--plan-sha256", required=True)
        s.add_argument("--dir", type=Path, required=True, help="run directory for captures, chunks and scores")
        if name == "capture":
            s.add_argument("--url", default="http://127.0.0.1:18795/kitchen/")
            s.add_argument("--robot", action="append", help="capture only these archetypes")
            s.add_argument("--arm", action="append", help="capture only these arms")
            s.add_argument("--timeout-s", type=int, default=3600)
            s.add_argument("--capture-script", type=Path, default=HERE / "capture_eye_trajectory.mjs",
                           help="the recorder to run, e.g. the copy at the kitchen build commit of an exported tree")
        if name == "score":
            s.add_argument("--model-dir", type=Path, required=True)
            s.add_argument("--device", default="mps")
            s.add_argument("--python", default=sys.executable)
    args = parser.parse_args()
    try:
        if args.command == "plan":
            require(not args.out.exists(), f"{args.out} exists; a plan is written once")
            arms = [(a.split(":")[0], int(a.split(":")[1])) for a in args.arms.split(",")]
            plan = make_plan(args.robots.split(","), arms, args.future_frames, args.checkpoint_sha256,
                             args.kitchen_build_commit, args.note)
            args.out.write_text(json.dumps(plan, indent=1, sort_keys=True) + "\n")
            print(json.dumps({"plan": str(args.out), "plan_sha256": sha256(args.out)}))
            return
        plan = load_plan(args.plan, args.plan_sha256)
        args.dir.mkdir(parents=True, exist_ok=True)
        cells = [(a["name"], robot) for a in plan["selection"]["arms"] for robot in plan["selection"]["robots"]]
        if args.command == "capture":
            for name, robot in cells:
                if args.robot and robot["archetype"] not in args.robot or args.arm and name not in args.arm:
                    continue
                out = args.dir / f"{name}.{robot['robot_id']}.capture.jsonl"
                require(not out.exists(), f"{out} exists; captures are not appended")
                command = capture_command(plan, name, robot, args.url, out, args.timeout_s, args.capture_script)
                print(json.dumps({"step": "capture", "arm": name, "robot": robot["robot_id"], "command": command,
                                  "capture_script_sha256": sha256(args.capture_script)}), flush=True)
                subprocess.run(command, check=True, timeout=args.timeout_s + 120)
            return
        if args.command == "score":
            for name, robot in cells:
                capture = args.dir / f"{name}.{robot['robot_id']}.capture.jsonl"
                if not capture.exists():
                    print(json.dumps({"step": "score", "arm": name, "robot": robot["robot_id"], "skipped": "no capture"}),
                          flush=True)
                    continue
                for chunk in chunks(capture, args.dir, f"{name}.{robot['robot_id']}"):
                    out = chunk.with_suffix(".scores.jsonl")
                    if out.exists():
                        continue
                    command = [args.python, str(HERE / "score_eye_trajectory.py"), "--model-dir", str(args.model_dir),
                               "--device", args.device, "--scratch-dir", str(args.dir), str(chunk)]
                    print(json.dumps({"step": "score", "chunk": str(chunk)}), flush=True)
                    result = subprocess.run(command, check=True, capture_output=True, timeout=3600)
                    partial = out.with_suffix(".partial")
                    partial.write_bytes(result.stdout)
                    partial.rename(out)
                    sys.stderr.write(result.stderr.decode(errors="replace"))
            return
        reports = {}
        for spec in plan["selection"]["arms"]:
            scores = sorted(args.dir.glob(f"{spec['name']}.*.chunk*.scores.jsonl"))
            if not scores:
                continue
            rows = eye.scored(scores)
            report = reports[spec["name"]] = build_report(plan, args.plan_sha256, spec["name"], rows)
            (args.dir / f"{spec['name']}.windows.jsonl").write_text(
                "".join(json.dumps(window_log(r, spec["name"], args.plan_sha256)) + "\n" for r in rows))
            print(f"arm {spec['name']}{' (primary)' if spec['primary'] else ''}: {report['verdict']}", file=sys.stderr)
            eye.report(report["pooled"])
            for name, group in report["pooled"]["strata"].items():
                f = group["final"]
                print(f"  stratum {name}: {group['windows']} windows, final error median BADAS "
                      f"{f['median_badas_error_m']:.3f} m vs constant twist {f['median_constant_twist_error_m']:.3f} m, "
                      f"BADAS {f['wins']}-{f['losses']}-{f['ties']}", file=sys.stderr)
        require(reports, "no scored windows")
        (args.dir / "report.json").write_text(json.dumps(dict(schema=REPORT_SCHEMA, plan_sha256=args.plan_sha256,
                                                              arms=reports), indent=1, allow_nan=False) + "\n")
        print(json.dumps({"report": str(args.dir / "report.json"), "plan_sha256": args.plan_sha256,
                          "arms": {k: dict(windows=v["windows"], verdict=v["verdict"]) for k, v in reports.items()}}))
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as exc:
        parser.exit(1, f"badas_baseline_batch: {exc}\n")


if __name__ == "__main__":
    main()

"""Validate each frozen run and pair the incumbent measurements by original seed."""

import hashlib
import json
import math
from pathlib import Path
import re
import sys

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from pilot import ARMS, COUNT, HORIZON, LOOKS, NS_LIMIT, SEEDS, pin, reached, schedule
from policy import UPDATES


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def natural(x, minimum=0):
    return type(x) is int and x >= minimum


def finite(x):
    return type(x) in (int, float) and math.isfinite(x)


def fingerprint(value):
    return isinstance(value, str) and re.fullmatch("[a-f0-9]{64}", value) is not None


def validate_eval(report, split, batch=0):
    require(report["split"] == split and report["batch"] == batch
            and report["n"] == COUNT and natural(report["passes"]) and report["passes"] <= COUNT
            and report["commands"] == COUNT * HORIZON, "wrong panel or denominator")
    require(fingerprint(report["trace"]) and natural(report["cpu_ns"], 1)
            and natural(report["wall_ns"], 1), "invalid evaluation trace")
    errors = report["mean_absolute_error"]
    require(len(errors) == 3 and all(finite(x) and x >= 0 for x in errors)
            and natural(report["inference_ns"], 1) and report["inference_ns"] <= report["wall_ns"],
            "invalid velocity or inference measurement")
    require(all(natural(report[k]) for k in ("falls", "slides", "saturations", "left_contacts"))
            and report["falls"] + report["passes"] <= COUNT, "invalid physical counters")
    if split == "patch":
        require(report["left_contacts"] > 0, "patch missed by every foot")
    scores = report["returns"]
    require(len(scores) == COUNT and all(finite(x) and 0 <= x <= 1 for x in scores)
            and report["mean_return"] == math.fsum(scores)/COUNT, "invalid return")


def validate_curve(arm, result):
    rows = result["curve"]
    require(len(rows) == len(LOOKS) and fingerprint(result["initial"]), "missing checkpoints")
    last_wall = last_cpu = views = validation = 0
    exact = arm in ("equivariant", "oversized")
    require(natural(result["setup_ns"], 1), "invalid setup")
    for value in [result["initial_defect"]] + [r["defect"] for r in rows]:
        require(finite(value) and value >= 0 and (not exact or value <= 2e-12), "unverified symmetry")
    for n, row in zip(LOOKS, rows, strict=True):
        require(row["episodes"] == n and row["steps"] == n*HORIZON
                and all(fingerprint(row[k]) for k in ("model", "source")), "wrong checkpoint")
        views += n * HORIZON * UPDATES
        images = views if arm == "augment" else 0
        require(row["train_views"] == row["backwards"] == views + images
                and row["synthetic"] == images
                and row["virtual_unique"] == (n*HORIZON if images else 0), "incorrect view accounting")
        validate_eval(row["look"], "look", n)
        validate_eval(row["test"], "final")
        require(row["attained"] is reached(row["look"]["passes"]), "false stopping event")
        validation += row["look"]["wall_ns"]
        require(all(natural(row[k], 1) for k in
                    ("collection_ns", "training_ns", "wall_ns", "cpu_ns", "audit_ns"))
                and row["validation_ns"] == validation and row["cpu_ns"] > last_cpu
                and row["wall_ns"] - last_wall >= row["collection_ns"] + row["training_ns"]
                    + row["look"]["wall_ns"], "incomplete source costs")
        last_wall, last_cpu = row["wall_ns"], row["cpu_ns"]
    validate_eval(result["patch"], "patch")
    validate_eval(result["shift"], "shift")


def read_run(path, arm, seed, protocol):
    lines = [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
    require(len(lines) == 2, f"{arm} {seed}: require one run and one meter")
    run, m = lines
    require(run["schema"] == "frob.equiv-run/1" and run["pilot"] == "PILOT-EQUIV-01"
            and run["protocol"] == protocol and (run["arm"], run["seed"]) == (arm, seed)
            and run["device"] == 0 and run["physical_steps_per_episode"] == 920,
            f"{arm} {seed}: different protocol, arm, device or duration")
    require(m["schema"] == "frob.envelope_meter/1" and m["metered_pilot"] == run["pilot"]
            and m["scope"] == "gate:KILL-EQUIV" and m["request"] == "R15"
            and m["class_of_record"] == "E1" and m["outcome"] == "completed"
            and isinstance(m["token"], str) and m["token"] and run["token"] == m["token"]
            and isinstance(m["machine"], str) and m["machine"]
            and m["job"] == ("uv run --offline --isolated --no-project --no-build --python 3.12 "
                             "--with numpy==2.2.6 --with mujoco==3.2.7 -- python -I -B "
                             f"tools/pilots/cortex_equiv/pilot.py run {arm} {seed}"),
            f"{arm} {seed}: foreign meter")
    d = m["demand"]
    require(d["scope"] == m["scope"] and d["machine"] == m["machine"]
            and d["devices"] == m["devices"] == [0] and d["cores"] == 3
            and d["memory_bytes"] == 5*2**30 and d["wall_s_upper"] == 1200,
            "unregistered demand")
    require(natural(m["device_us"], 1) and m["device_us"] == m["wall_us"]
            and m["device_us"] == m["after_device_us"] - m["before_device_us"]
            and 0 <= m["before_device_us"] < m["after_device_us"] <= 36_000_000_000
            and m["device_us"]*1000 <= NS_LIMIT and natural(run["total_ns"], 1)
            and run["total_ns"] <= m["device_us"]*1000 + 1000
            and natural(m["core_us"]) and natural(m["peak_memory_bytes"], 1)
            and abs(m["device_seconds"]*1e6 - m["device_us"]) < .5
            and abs(m["core_seconds"]*1e6 - m["core_us"]) < .5
            and m["peak_memory_bytes"] <= 5*2**30, f"{arm} {seed}: impossible meter")
    if arm in ARMS:
        validate_curve(arm, run["result"])
        curve = run["result"]["curve"]
        require(run["total_ns"] >= curve[-1]["wall_ns"] + sum(r["test"]["wall_ns"] for r in curve)
                + run["result"]["patch"]["wall_ns"] + run["result"]["shift"]["wall_ns"],
                f"{arm} {seed}: incomplete run time")
    return run, m


def milestone(curve):
    reached_row = next((row for row in curve if row["attained"]), None)
    row = reached_row or curve[-1]
    return dict(censored=reached_row is None, steps=row["steps"], wall_ns=row["wall_ns"],
                cpu_ns=row["cpu_ns"], look=row["episodes"], passes=row["look"]["passes"])


def affordable(rows, budget, unit="wall_ns"):
    require(natural(budget) and unit in ("wall_ns", "cpu_ns"), "invalid budget")
    costs = [r[unit] for r in rows]
    require(all(natural(x, 1) for x in costs) and all(a < b for a, b in zip(costs, costs[1:])),
            "nonmonotone cost")
    return next((r for r in reversed(rows) if r[unit] <= budget), None)


def paired(x, y, ratio=False):
    require(len(x) == len(y) == len(SEEDS) and all(finite(z) for z in (*x, *y))
            and (not ratio or min(y) > 0), "invalid paired sample")
    idx = np.random.default_rng(618053).integers(0, len(x), (4096, len(x)))
    def contrast(a, b):
        return a/b if ratio else a-b
    samples = contrast(np.mean(np.array(x)[idx], axis=1), np.mean(np.array(y)[idx], axis=1))
    return dict(value=math.fsum(x)/math.fsum(y) if ratio else (math.fsum(x)-math.fsum(y))/len(x),
                interval=np.quantile(samples, [.025, .975]).tolist())


def verdict(step_ratio, margin, *, complete, controls, censored, ceiling_reached):
    if ceiling_reached or not complete or not controls:
        return "inconclusive"
    require(finite(step_ratio) and step_ratio > 0 and finite(margin), "invalid comparison")
    if margin < 0 or (not censored and step_ratio > .70):
        return "falsifier-holds"
    if censored or margin == 0:
        return "inconclusive"
    return "falsifier-rejected"


def controls(records):
    p = records["potency", SEEDS[0]]
    for key in ("half", "full"):
        validate_eval(p[key], "final")
    potency = (p["originals"] == p["virtual"] == 320 and p["full_rows"] == 640
               and finite(p["defect"]) and 0 <= p["defect"] < 1e-12
               and p["half"]["trace"] == p["full"]["trace"])
    c = records["nulls", SEEDS[0]]
    require([r["arm"] for r in c["trials"]] == list(ARMS[:3]), "missing null arm")
    failures = []
    for trial in c["trials"]:
        for name in ("zero", "random"):
            validate_eval(trial[name], "final")
            if reached(trial[name]["passes"]):
                failures.append([trial["arm"], name])
    latches = (c["deterministic"] is False and 0 <= c["fixed_defect"] <= 2e-12
               and min(c["left"], c["right"]) >= 128 and c["left"]+c["right"] <= 1024)
    comparison = paired(*[[records[a, s]["patch"]["mean_return"] for s in SEEDS]
                          for a in ("equivariant", "oversized")])
    return dict(potency=potency, nulls=not failures, latches=latches,
                oversized=comparison["value"] > 0, null_failures=failures, patch_margin=comparison)


def summarize(directory, protocol):
    records, meters, launches = {}, [], []
    for arm, seed in schedule():
        source = directory / f"{arm}-{seed}.jsonl"
        run, meter = read_run(source, arm, seed, protocol)
        require(not meters or meter["before_device_us"] == meters[-1]["after_device_us"],
                "nonconsecutive R15 reservations")
        require(meter["token"] not in {m["token"] for m in meters}, "reused launch token")
        meters.append(meter)
        records[arm, seed] = run["result"]
        launches.append(dict(arm=arm, seed=seed, token=meter["token"], total_ns=run["total_ns"],
                             device_us=meter["device_us"], outcome=meter["outcome"],
                             core_us=meter["core_us"], peak_memory_bytes=meter["peak_memory_bytes"],
                             started=meter["started"], finished=meter["finished"],
                             scope=meter["scope"], request=meter["request"], job=meter["job"],
                             stdout_sha256=hashlib.sha256(source.read_bytes()).hexdigest()))
    require(len({m["machine"] for m in meters}) == 1, "multiple machines")
    measured = sum(m["device_us"] for m in meters)
    require(measured == meters[-1]["after_device_us"] - meters[0]["before_device_us"],
            "unmatched R15 usage")
    checks = controls(records)
    rows = {a: [] for a in ARMS}
    for seed in SEEDS:
        curves = [records[a, seed]["curve"] for a in ARMS]
        require(all(len({x["source"] for x in xs}) == 1 for xs in zip(*curves, strict=True)),
                "different source trajectories")
        require(records["raw", seed]["initial"] == records["augment", seed]["initial"],
                "different ordinary starts")
        wall = min(c[-1]["wall_ns"] for c in curves[:3])
        cpu = min(c[-1]["cpu_ns"] for c in curves[:3])
        for arm, curve in zip(ARMS, curves, strict=True):
            model = records[arm, seed]
            row = milestone(curve)
            row.update(seed=seed, final=curve[-1]["test"]["mean_return"],
                       final_passes=curve[-1]["test"]["passes"],
                       patch=model["patch"]["mean_return"], patch_passes=model["patch"]["passes"],
                       shift=model["shift"]["mean_return"], shift_passes=model["shift"]["passes"],
                       wall_budget_ns=wall, cpu_budget_ns=cpu)
            for budget, label in [(wall, "wall"), (cpu, "cpu")]:
                chosen = affordable(curve, budget, label+"_ns")
                row[label+"_steps"] = chosen["steps"] if chosen else None
                row[label+"_score"] = chosen["test"]["mean_return"] if chosen else 0.
            rows[arm].append(row)
    def vector(arm, name):
        return [r[name] for r in rows[arm]]
    def compare(name, baseline="augment", ratio=False):
        return paired(vector("equivariant", name), vector(baseline, name), ratio)
    ratios = compare("steps", "raw", True)
    wall_delta, cpu_delta = compare("wall_score"), compare("cpu_score")
    censored = any(row["censored"] for a in ("raw", "equivariant") for row in rows[a])
    valid = all(checks[k] for k in ("potency", "nulls", "latches", "oversized"))
    decision = verdict(ratios["value"], wall_delta["value"], complete=True, controls=valid,
                       censored=censored, ceiling_reached=meters[-1]["after_device_us"] >= 36_000_000_000)
    means = {a: {key: math.fsum(vector(a, key))/len(SEEDS) for key in
                 ("steps", "wall_ns", "cpu_ns", "final", "patch", "shift", "wall_score", "cpu_score")}
             for a in ARMS}
    for a in ARMS:
        means[a]["censored"] = sum(vector(a, "censored"))
        means[a]["outside"] = (means[a]["patch"] + means[a]["shift"]) / 2
    ranks = {k: sorted(ARMS[:3], key=lambda a: means[a][k], reverse=(k == "outside"))
             for k in ("steps", "wall_ns", "outside")}
    return dict(schema="frob.equiv-pilot/1", pilot="PILOT-EQUIV-01", protocol=protocol,
                request="R15", device=0, scope="gate:KILL-EQUIV", launches=launches,
                device_us=measured, prior_r15_us=meters[0]["before_device_us"],
                machine_sha256=hashlib.sha256(meters[0]["machine"].encode()).hexdigest(),
                measurements={f"{arm}-{seed}": data for (arm, seed), data in records.items()},
                total_r15_us=meters[-1]["after_device_us"], controls=checks, means=means, per_seed=rows,
                rankings=ranks, ratio=ratios, wall_delta=wall_delta, cpu_delta=cpu_delta,
                final_delta=compare("final", "raw"), patch_delta=compare("patch", "raw"),
                censored=censored, verdict=decision,
                sample_clause=not censored and ratios["value"] <= .70,
                compute_clause=wall_delta["value"] > 0,
                beyond_seed_spread=decision == "falsifier-rejected" and wall_delta["interval"][0] > 0)


def publish(directory, protocol):
    """Attach the metered observations to copies of the standard harness events.

    Leave each original event, transcript and command output intact. Publish
    failures too, even if the measurement stopped before a result existed.
    """
    raw, = (directory / "logs" / "pilot_cortex_equiv").glob("*.ndjson")
    events = [json.loads(line) for line in raw.read_text().splitlines()]
    require(events[0]["event"] == "start" and events[-1]["event"] == "summary", "missing boundaries")
    events[0].update(tool="incumbent", evidence_class=None, request="R15", protocol=protocol,
                     ruling="owner-approved for 10 total device-hours, one existing device, no provisioning")
    result = directory / "result.json"
    summary = json.loads(result.read_text()) if result.exists() and result.stat().st_size else None
    log = []
    for e in events:
        log.append(e)
        if e["event"] != "cmd":
            continue
        arm, seed = e["argv"][-2:]
        output = directory / f"{arm}-{seed}.jsonl"
        if output.exists():
            require(hashlib.sha256(output.read_bytes()).hexdigest() == e["stdout_sha256"],
                    "stdout changed after dispatch")
            # Include failed but charged launches. Admission refusals have
            # no settlement, so never manufacture a meter on their behalf.
            for line in reversed(output.read_text().splitlines()):
                try:
                    candidate = json.loads(line)
                except ValueError:
                    continue
                if isinstance(candidate, dict) and candidate.get("schema") == "frob.envelope_meter/1":
                    e["meter"] = candidate
                    break
        if (e["exit"] == 4 and output.exists() and "FROB-REF-761" in output.read_text()
                and not any(v["event"] == "refusal" and v["step"] == e["step"] for v in events)):
            log.append(dict(e, event="refusal", code="FROB-REF-761", expected=False))
    end = log.pop()
    # Keep STD-E2E's gate objects and observed assertion counts. This
    # development oracle cannot authorize a native gate.
    end.update(verdict=summary["verdict"] if summary else "inconclusive",
               pilot_gates=["KILL-EQUIV"], gates_claimable=False)
    end["refusals_unexpected"] = sum(1 for e in log if e["event"] == "refusal" and not e.get("expected"))
    log.append(end)
    destination = directory.parent / raw.name
    body = hashlib.sha256()
    with destination.open("xb") as f:
        for i, e in enumerate(log):
            e["seq"] = i
            if e["event"] == "summary":
                e["body_sha256"] = body.hexdigest()
            line = (json.dumps(e, separators=(",", ":"), allow_nan=False)+"\n").encode()
            f.write(line)
            body.update(line)
    with destination.with_suffix(".transcript.txt").open("x") as f:
        f.write(raw.with_suffix(".transcript.txt").read_text())
        print("Pilot verdict", end["verdict"], file=f)
    print(destination)


def main():
    command, *args = sys.argv[1:]
    if command == "schedule" and not args:
        for arm, seed in schedule():
            print(arm, seed)
        return
    if command == "publish" and len(args) == 2:
        publish(Path(args[0]), args[1])
        return
    if command == "replay" and len(args) == 1:
        raw = Path(args[0])
        record = summarize(raw, pin(first_run=False))
        require(record == json.loads((raw / "result.json").read_text()), "changed measurement")
        print(record["verdict"])
        return
    protocol = pin()
    if command == "check" and not args:
        print(protocol)
    elif command == "verify" and len(args) == 3:
        _, m = read_run(Path(args[0]), args[1], int(args[2]), protocol)
        print(json.dumps(m, separators=(",", ":")))
    elif command == "summary" and len(args) == 1:
        print(json.dumps(summarize(Path(args[0]), protocol), allow_nan=False, separators=(",", ":")))
    else:
        raise SystemExit("expected check, schedule, verify FILE ARM SEED, or summary DIR")


if __name__ == "__main__":
    main()

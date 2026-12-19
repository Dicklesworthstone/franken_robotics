#!/usr/bin/env python3
"""BD-326. Recompute a registered native comparison from raw arm traces.

The experimental unit is one training seed. Each look uses a new panel
of base scenes. Average the orbit inside each scene before bounding its
[0,1] tracking return. The observed pass fraction, including overloads
and short travel, is a distinct outcome. Never turn a crossing, a copied
transition, an unobserved time point or a diagnostic override into a win.
"""
import collections
import fractions
import functools
import hashlib
import json
import math
from pathlib import Path
import random
import re
import statistics
import struct
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
DOMAIN = "frob.cortex.equivariance.planar/1"
SEEDS = (243059, 247337, 250123, 254951, 260017, 267031, 272843, 277373, 283463, 291233)
ARMS = ("N", "A", "E", "Np", "Ap", "Ep", "L", "M")
FREE = dict(zip(ARMS, (993, 993, 249, 984, 984, 984, 497, 249), strict=True))
STEPS = (160, 320, 640, 1280, 2560, 5120)
BATTERY = ("test", "patch", "shift")
SPLITS = ("Test", "LeftPatch", "Shift")
ALPHA, TARGET, MAX_RATIO, SLACK, FLOOR = .05, .60, .70, .02, .60
RESAMPLES = 4096
MEAN = statistics.fmean
F = fractions.Fraction


def require(ok, why):
    if not ok:
        raise ValueError(why)


def unique(pairs):
    value = dict(pairs)
    require(len(value) == len(pairs), "duplicate JSON key")
    return value


def parse(text):
    def invalid(value):
        raise ValueError(f"nonfinite number {value}")
    return json.loads(text, object_pairs_hook=unique, parse_constant=invalid)


def blake(data):
    return bytes.fromhex(subprocess.check_output(["b3sum", "--no-names"], input=data).decode().strip())


def pin(small):
    # Read live files independently of the executable. Requiring the
    # manifest and this reader in the digest prevents self-exclusion.
    manifest = "crates/frob-weights/examples/cortex_equivariance/protocol.rs"
    source = (ROOT / manifest).read_text()
    body = source.split("sources!(", 1)[1].split(");", 1)[0]
    paths = re.findall(r'"([a-zA-Z0-9_/.-]+)"', body)
    require(len(set(paths)) == len(paths) and len(paths) >= 32 and
            {manifest, "scripts/e2e/cortex_equivariance.py"} <= set(paths),
            "missing or duplicate registration source")
    files = [ROOT / p for p in paths]
    require(all(p.resolve().is_relative_to(ROOT) and p.is_file() for p in files), "invalid source")
    digests = subprocess.check_output(["b3sum", "--no-names", *files]).decode().splitlines()
    require(len(digests) == len(files), "missing source digest")
    return blake(struct.pack("<Q", len(DOMAIN)) + DOMAIN.encode() + bytes([small]) +
                 b"".join(bytes.fromhex(h) for h in digests)).hex()


def digest(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value)


def integer(value, lower=0):
    return type(value) is int and value >= lower


def finite(value):
    return type(value) in (int, float) and math.isfinite(value)


def register(small):
    steps = STEPS[:2] if small else STEPS
    seeds = SEEDS[:2] if small else SEEDS
    dev, test = (64, 32) if small else (512, 128)
    arms = []
    for a in ARMS:
        lidar = a in ("L", "M")
        arms.append(dict(arm=a, label="diagnostic-override" if a == "M" else "native-planar",
                         design="velocity-quad-front-lidar" if lidar else "velocity-quad-sym",
                         tying={"N": "none", "A": "augmentation"}.get(a[0], "equivariant"),
                         observed=2 if lidar else 4, hidden=96 if a == "Ep" else 24,
                         bias=not a.endswith("p"), free=FREE[a]))
    return dict(study=DOMAIN, registration=pin(small), small=small, seeds=list(seeds),
                arms=arms, episodes=[s // 10 for s in steps], development=dev, evaluation=test,
                horizon=10, score_target=TARGET, alpha=ALPHA, upper_ratio=MAX_RATIO,
                return_slack=SLACK, patch_slack=SLACK, patch_floor=FLOOR, gate_claimable=False)


def panel(p, n, patch=False):
    require(integer(p["n"]) and p["n"] == n and digest(p["worlds"]) and digest(p["trace"]),
            "panel count or identity")
    require(finite(p["score"]) and 0 <= p["score"] <= 1 and finite(p["reward"]), "return")
    require(integer(p["passes"]) and p["passes"] <= n and integer(p["contacts"], int(patch)) and
            integer(p["crosses"]) and p["crosses"] <= n, "verdict or patch contacts")
    require(integer(p["ns"], 1) and integer(p["steps"]) and p["steps"] == n * 800 and
            integer(p["forwards"], n * 10), "panel effort")
    require(p["residual"] is None or (finite(p["residual"]) and p["residual"] >= 0), "residual")


def inspect(row, arm, reg):
    name = arm["arm"]
    for key, value in list(arm.items()) + [(k, reg[k]) for k in ("study", "registration", "small")]:
        require(row[key] == value and type(value) is type(row[key]), f"{name} {key}")
    require(row["class"] == "D2" and row["gate_claimable"] is False, "inadmissible pairing class")
    require(len(row["looks"]) == len(reg["episodes"]), "changed cadence")
    require(integer(row["wall_ns"], 1) and row["wall_ns"] <= 3_600_000_000_000, "E0 wall")
    n, dev, order = reg["evaluation"], reg["development"], arm["observed"]
    fixed, addresses = {}, set()
    previous = {}
    extra = 0
    for k, (p, episodes) in enumerate(zip(row["looks"], reg["episodes"], strict=True), 1):
        for key in ("look", "episodes", "steps", "updates", "optimizer_steps", "forwards", "backwards",
                    "physics", "probe", "validation_steps", "development_steps", "base_ns", "learner_ns",
                    "validation_ns", "clock_ns", "probe_ns", "collection_ns"):
            require(integer(p[key], previous.get(key, 0) + 1), f"{name} nonmonotone {key}")
        for key in ("drops", "copies", "expansions", "pullbacks", "training_failures"):
            require(integer(p[key], previous.get(key, 0)), f"{name} invalid {key}")
        steps = episodes * 10
        require((p["look"], p["episodes"], p["steps"], p["updates"]) ==
                (k, episodes, steps, episodes // 16), "unregistered work or look")
        require(all(digest(p[key]) for key in ("worlds", "calibration", "trajectory", "weights")),
                "missing model or world identity")
        require((p["export"] is None if name == "M" else digest(p["export"])) and
                integer(p["transfer_ns"]) and (p["transfer_ns"] == 0) == (name == "M"), "export leakage")
        require(p["physics"] == p["probe"] == steps * 80 and
                p["development_steps"] == k * dev * 800 and p["validation_steps"] == k * 16 * 800 and
                p["training_failures"] <= episodes, "physical steps")
        tied = arm["tying"] == "equivariant"
        require(p["pullbacks"] == int(tied) * p["optimizer_steps"] and
                p["expansions"] == int(tied) * (p["optimizer_steps"] + 1), "tied work")
        orders = p["orders"]
        require(len(orders) == p["updates"] and all(integer(x, 1) and x in (1, 2, 4) and
                x <= order and (not tied or x == order) for x in orders) and
                orders[:previous.get("updates",0)] == previous.get("orders", []), "augmentation orders")
        copies = 160 * sum(x - 1 for x in orders) if name[0] == "A" else 0
        require(p["copies"] == copies and p["drops"] <= p["updates"] and
                (name[0] == "A" or tied or set(orders) == {1}), "augmented work")
        require(p["optimizer_steps"] % p["updates"] == 0 and
                p["backwards"] == 2 * (steps + copies) * (p["optimizer_steps"] // p["updates"]),
                "backward counts")
        for key, size in (("validation", 16), ("development", dev), ("test", n), ("patch", n), ("shift", n)):
            panel(p[key], size, key == "patch")
            worlds = p[key]["worlds"]
            if key != "development" and k > 1:
                require(worlds == fixed[key], "moved comparison panel")
            else:
                require(worlds not in addresses, "overlapping evaluation panel")
                addresses.add(worlds)
                if key != "development":
                    fixed[key] = worlds
        require(p["worlds"] not in addresses, "training panel reused")
        extra += p["transfer_ns"] + p["development"]["ns"]
        require(p["gpu_ns"] == 0 and p["clock_ns"] == p["base_ns"] + extra <= row["wall_ns"] and
                sum(p[x] for x in ("learner_ns","probe_ns","collection_ns","validation_ns")) <= p["base_ns"],
                "time accounting")
        previous = p
    require(len(row["controls"]) == 3, "control coverage")
    for check, split, key in zip(row["controls"], SPLITS, BATTERY, strict=True):
        require(check["split"] == split, "control split")
        for role in ("zero", "random"):
            p = check[role]
            panel(p, n, key == "patch")
            require(p["worlds"] == fixed[key], "control addresses")


def check_pair(a, b):
    require(a["seed"] == b["seed"] and a["design"] == b["design"], "unpaired seed or design")
    for u, v in zip(a["looks"], b["looks"], strict=True):
        for k in ("steps", "physics", "probe", "worlds", "calibration"):
            require(u[k] == v[k], f"unpaired {k}")
        for k in ("validation", "development", *BATTERY):
            require(u[k]["worlds"] == v[k]["worlds"], f"unpaired {k} worlds")


def deterministic(data):
    if isinstance(data, list):
        return [deterministic(item) for item in data]
    if isinstance(data, dict):
        return {k: deterministic(v) for k, v in data.items() if k != "ns" and not k.endswith("_ns")}
    return data


def read(path, seed, reg):
    raw = Path(path).read_bytes()
    require(raw.endswith(b"\n"), "unterminated run")
    rows = [parse(line) for line in raw.splitlines()]
    require(len(rows) == len(ARMS) and {r["arm"] for r in rows} == set(ARMS), "arm coverage")
    by_arm = {r["arm"]: r for r in rows}
    index = reg["seeds"].index(seed)
    start = index % len(ARMS)
    expected = ARMS[start:] + ARMS[:start]
    require(tuple(r["arm"] for r in rows) == (expected[::-1] if index % 2 else expected),
            "arm order changed")
    for arm in reg["arms"]:
        r = by_arm[arm["arm"]]
        require(integer(r["seed"]) and r["seed"] == seed, "seed substitution")
        inspect(r, arm, reg)
        check_pair(by_arm["L" if r["arm"] in ("L","M") else "N"], r)
    return by_arm, hashlib.sha256(raw).hexdigest()


def look(row, order):
    dev, k = row["development"], row["look"]
    alpha = ALPHA / (k * (k + 1))
    # Averages of whole orbits are independent bounded returns. The
    # mirrored readings inside one orbit are never independent trials.
    require(dev["n"] % order == 0, "partial orbit")
    n = dev["n"] // order
    radius = math.sqrt(-math.log(alpha) / (2 * n))
    lower = dev["score"] - radius
    return dict(steps=row["steps"], clock_ns=row["clock_ns"], units=n, look=k,
                alpha=alpha, score=dev["score"], rate=dev["passes"]/dev["n"], lower=lower,
                crossed=dev["score"] >= TARGET, attained=lower > TARGET)


def stop(row):
    points = [look(p, row["observed"]) for p in row["looks"]]
    crossed = next((p["look"] for p in points if p["crossed"]), None)
    attained = next((p["look"] for p in points if p["attained"]), None)
    at = row["looks"][attained - 1 if attained else -1]
    cap = row["looks"][-1]
    return dict(seed=row["seed"], arm=row["arm"], label=row["label"], looks=points,
                crossing=crossed, attainment=attained, censored=attained is None,
                steps=at["steps"], physics=at["physics"], copies=at["copies"],
                acquisition_steps=at["physics"]+at["probe"]+at["validation_steps"]+at["development_steps"],
                clock_ns=at["clock_ns"], learner_ns=at["learner_ns"],
                learner_share=at["learner_ns"]/at["clock_ns"], gpu_ns=at["gpu_ns"],
                final_development=cap["development"]["score"],
                final_weights=cap["weights"], training_trace=cap["trajectory"],
                battery={k: dict(score=cap[k]["score"], reward=cap[k]["reward"],
                                 rate=cap[k]["passes"]/cap[k]["n"], n=cap[k]["n"],
                                 contacts=cap[k]["contacts"], residual=cap[k]["residual"])
                         for k in BATTERY})


def exact_step_ratio(pairs):
    """Enumerate the full n**n paired bootstrap, with integer multiplicities.

    This resolves the percentile endpoints of the empirical distribution
    exactly. It is not an exact frequentist coverage guarantee.
    """
    require(1 <= len(pairs) <= 10 and all(integer(a,1) and integer(b,1) for a,b in pairs),
            "step ratios need one to ten positive paired counts")
    unit = collections.Counter(pairs)
    dist = {(0,0): 1}
    for _ in pairs:
        nxt = collections.Counter()
        for (a,b), mass in dist.items():
            for (x,y), weight in unit.items():
                nxt[a+x,b+y] += mass*weight
        dist = nxt
    ratios = collections.Counter()
    for (a,b), mass in dist.items():
        ratios[F(a,b)] += mass
    total = len(pairs) ** len(pairs)
    require(sum(ratios.values()) == total, "incomplete bootstrap")
    cum, low, high = 0, None, None
    for ratio, mass in sorted(ratios.items()):
        cum += mass
        if low is None and cum * 40 >= total:
            low = ratio
        if cum * 40 >= total * 39:
            high = ratio
            break
    center = F(sum(a for a,_ in pairs), sum(b for _,b in pairs))
    return dict(value=float(center), lower=float(low), upper=float(high),
                fractions=list(map(str,(low,center,high))), outcomes=total, pairs=len(pairs))


@functools.lru_cache(maxsize=2)
def indices(n):
    rng = random.Random(0x4D4152524F57)
    return tuple(tuple(rng.randrange(n) for _ in range(n)) for _ in range(RESAMPLES))


def interval(pairs, ratio=False):
    n = len(pairs)
    require(n > 0 and all(finite(a) and finite(b) and (not ratio or b > 0)
                          for a, b in pairs), "invalid paired statistic")
    xs, ys = zip(*pairs)
    if ratio:
        def statistic(ix):
            return sum(xs[i] for i in ix)/sum(ys[i] for i in ix)
    else:
        diffs = tuple(x-y for x,y in pairs)
        def statistic(ix):
            return sum(diffs[i] for i in ix)/n
    samples = sorted(statistic(ix) for ix in indices(n))
    return dict(value=statistic(range(n)), lower=samples[(RESAMPLES-1)//40],
                upper=samples[RESAMPLES - 1 - (RESAMPLES-1)//40], pairs=n)


def at_time(row, limit):
    return next((p for p in reversed(row["looks"]) if p["clock_ns"] <= limit), None)


def compare(data, stops, a, b):
    ab = [(group[a],group[b]) for group in stops]
    def metric(key, ratio=False):
        return interval([(x[key],y[key]) for x,y in ab], ratio)
    samples = exact_step_ratio([(x["steps"],y["steps"]) for x,y in ab])
    table = {part: {k: interval([(x["battery"][part][k], y["battery"][part][k]) for x,y in ab])
                    for k in ("score","rate","reward")} for part in BATTERY}
    wall = []
    for group in data:
        cap = min(group[arm]["looks"][-1]["clock_ns"] for arm in (a,b))
        x, y = (at_time(group[arm],cap) for arm in (a,b))
        # No extrapolation to future checkpoints. An unaffordable first
        # policy earns zero tracking score, with the missing model visible.
        def readback(p):
            return (p["steps"],p["test"]["score"]) if p is not None else (None,0.)
        wall.append(dict(seed=group[a]["seed"], limit_ns=cap, first=readback(x), second=readback(y)))
    equal_time = interval([(r["first"][1],r["second"][1]) for r in wall])
    return dict(numerator=a, denominator=b, pairs=len(ab), steps_ratio=samples,
                acquisition_ratio=metric("acquisition_steps",True),
                wall_ratio=metric("clock_ns",True), learner_ratio=metric("learner_ns",True),
                gpu_ratio=None, gpu_reason="both CPU", equal_time=equal_time, cutoffs=wall,
                final_difference=metric("final_development"),
                noninferiority=interval([(x["final_development"],(1-SLACK)*y["final_development"])
                                         for x,y in ab]),
                battery=table)


def potency():
    # Synthetic accounting defect. Under the same label give N 30% fewer
    # transitions, leaving the claimed paired seed and worlds unchanged.
    base = [dict(steps=x,physics=x*80,probe=x*80,worlds="w",calibration="c") for x in STEPS]
    planted = [dict(p, steps=p["steps"]*7//10) for p in base]
    def arm(xs):
        return dict(seed=1,design="synthetic",looks=xs)
    detected = False
    try:
        check_pair(arm(planted),arm(base))
    except ValueError as err:
        detected = str(err) == "unpaired steps"
    result = exact_step_ratio([(7*(i+10),10*(i+10)) for i in range(10)])
    require(detected and result["fractions"] == ["7/10"]*3, "undetected planted allocation")
    return dict(kind="synthetic", detected=detected, ratio=result)


def preanalysis(reg):
    n = len(reg["seeds"])
    reachable = []
    for k in range(1,len(reg["episodes"])+1):
        radius = math.sqrt(math.log(k*(k+1)/ALPHA)/(2*(reg["development"]//4)))
        if 1-radius > TARGET:
            reachable.append(k)
    require(reachable and reg["episodes"][0]/reg["episodes"][-1] <= MAX_RATIO, "unreachable verdict")
    return dict(type="fixed-n", n=n, return_range=[0,1], unit="paired training seed",
                criterion="bounded tracking return, Hoeffding lower > 0.60 at 0.05/[k(k+1)]",
                independent_unit="one scene orbit", attainable_looks=reachable,
                censor="first attainment else common cap, restricted mean",
                steps_interval="paired percentile 95%, all n**n resamples",
                other_intervals="paired percentile 95%, 4096 common resamples",
                equal_time="last test score affordable at smaller terminal acquisition time per pair",
                missing_policy_score=0, patch="fixed world left 0.045, right 0.850",
                sample_limit=MAX_RATIO, patch_floor=FLOOR, patch_slack=SLACK,
                final_return_slack=SLACK, gate_claimable=False,
                outcomes=["mechanics"] if reg["small"] else ["supported","contradicted","inconclusive"],
                potency=potency())


def summarize(data, reg):
    stops = [{a: stop(rows[a]) for a in ARMS} for rows in data]
    ranks = {}
    for a in ARMS:
        points = [s[a] for s in stops]
        last = [d[a]["looks"][-1] for d in data]
        ranks[a] = dict(label=points[0]["label"], n=len(points),
                        censored=sum(r["censored"] for r in points),
                        restricted_mean_steps=MEAN(r["steps"] for r in points),
                        mean_acquisition_clock_ns=MEAN(r["clock_ns"] for r in points),
                        mean_learner_share=MEAN(r["learner_share"] for r in points),
                        mean_final_score=MEAN(r["final_development"] for r in points),
                        mean_copies=MEAN(r["copies"] for r in last),
                        mean_expansions=MEAN(r["expansions"] for r in last),
                        mean_patch_rate=MEAN(r["battery"]["patch"]["rate"] for r in points),
                        gpu_ns=0)
    comparisons = {a+"/"+b: compare(data, stops,a,b) for a,b in
                   (("E","N"),("E","A"),("A","N"),("Ep","Np"),("Ep","Ap"),("Ap","Np"),("M","L"))}
    main = comparisons["E/N"]
    floor = interval([(s["E"]["battery"]["patch"]["rate"],0.) for s in stops])
    controls = [(r["seed"],a,p["split"],role,p[role]["score"])
                for d in data for a,r in d.items() for p in r["controls"] for role in ("zero","random")]
    failures = [c for c in controls if c[-1] >= TARGET]
    clauses = dict(samples=main["steps_ratio"]["upper"] <= MAX_RATIO,
                   final=main["noninferiority"]["lower"] > 0,
                   patch_relative=main["battery"]["patch"]["rate"]["lower"] >= -SLACK,
                   patch_floor=floor["lower"] > FLOOR, controls=not failures)
    equal = comparisons["E/A"]["equal_time"]
    equal_compute = ("supported" if equal["lower"] > 0 else
                     "contradicted" if equal["upper"] <= 0 else "inconclusive")
    return dict(protocol=reg, plan=preanalysis(reg), pairs=stops, arms=ranks, comparisons=comparisons,
                patch_rate=floor, controls=dict(total=len(controls), maximum=max(c[-1] for c in controls),
                                              failures=failures),
                measured_cpu_job_wall_hours=sum(r["wall_ns"] for d in data for r in d.values())/3.6e12,
                native_clauses=clauses, native_all=all(clauses.values()) if not reg["small"] else None,
                equal_compute=equal_compute if not reg["small"] else "mechanics",
                gate_claimable=False, diagnostic="M/L is diagnostic-override on front-only sensing")


def reduce(root, reg):
    data, receipts = [], {}
    for seed in reg["seeds"]:
        rows, sha = read(root / f"{seed}.jsonl",seed,reg)
        data.append(rows)
        receipts[str(seed)] = sha
    replay, receipts["replay"] = read(root / "replay.jsonl",reg["seeds"][0],reg)
    require(deterministic(replay) == deterministic(data[0]), "changed deterministic replay")
    result = summarize(data,reg)
    result["sha256"] = receipts
    result["replayed"] = list(ARMS)
    return result


def main(argv):
    small = argv[-1:] == ["--small"]
    if small:
        argv = argv[:-1]
    reg = register(small)
    if argv == ["pin"]:
        print(reg["registration"])
        return
    if argv == ["plan"]:
        result = dict(protocol=reg, plan=preanalysis(reg))
    elif len(argv) == 2 and argv[0] == "check":
        require(parse(Path(argv[1]).read_bytes()) == reg, "binary/reader registration mismatch")
        result = preanalysis(reg)
    elif len(argv) == 2 and argv[0] == "reduce":
        result = reduce(Path(argv[1]),reg)
    else:
        raise ValueError("expected pin, plan, check PROTOCOL or reduce DIRECTORY [--small]")
    print(json.dumps(result,separators=(",",":"),sort_keys=True,allow_nan=False))


if __name__ == "__main__":
    main(sys.argv[1:])

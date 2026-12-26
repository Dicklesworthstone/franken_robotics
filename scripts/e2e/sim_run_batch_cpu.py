"""Input generation and independent row checks for sim_run_batch_cpu.sh."""

from fractions import Fraction
import json
import math
from pathlib import Path
import random
import re
import sys
import tomllib


def default_profile():
    path = Path(__file__).resolve().parents[2] / "registries/contact_profiles.toml"
    with path.open("rb") as src:
        registry = tomllib.load(src)
    profile, = (p for p in registry["profile"] if p["name"] == registry["default"])
    step = Fraction(profile["step"])
    ticks = Fraction("0.24") / step
    require(ticks.denominator == 1, "0.24 seconds must cover whole steps")
    return profile, [step.numerator, step.denominator], ticks.numerator


def fixtures():
    for n in range(8):
        Path(f"box{n}.xml").write_text(f"""<mujoco><option timestep="0.002" cone="elliptic"/>
  <worldbody>
    <geom name="floor" type="plane" size="0 0 1" friction="0.4 0.005 0.0001"/>
    <body name="box" pos="0 0 0.1{n}">
      <joint name="z" type="slide" axis="0 0 1" damping="0.{n+1}"/>
      <geom type="box" size="0.1 0.1 0.05" mass="{n+1}" friction="0.{n+1} 0.005 0.0001"/>
    </body>
  </worldbody>
  <actuator><motor joint="z" gear="1"/></actuator>
</mujoco>""")
    Path("pair.xml").write_text("""<mujoco><option timestep="0.002" cone="elliptic"/>
 <asset><hfield name="a" nrow="3" ncol="3" size="1 1 0.1 0.1" elevation="0 0 0 0 1 0 0 0 0"/></asset>
 <worldbody>
   <geom name="ground" type="hfield" hfield="a"/>
   <body name="lid" pos="0 0 0.3"><freejoint/>
     <inertial pos="0 0 0" mass="1" diaginertia="0.1 0.1 0.1"/>
     <geom type="hfield" hfield="a"/>
   </body>
 </worldbody></mujoco>""")
    for factor, file in [(1, "nominal.ftask"), (0.5, "half.ftask")]:
        task = {
            "schema": "frob.task/1",
            "execution_authorized": False,
            "hardware_safety_signoff": False,
            "sim_to_real_certified": False,
            "randomization": {"mass_scale": [1, 1], "friction_scale": [factor, factor], "velocity_delta": [0, 0]},
        }
        Path(file).write_text(json.dumps(task, sort_keys=True, separators=(",", ":")))


def require(ok, message):
    if not ok:
        raise ValueError(message)


def checked(path, seed, count, quarantine=False):
    try:
        doc = json.loads(Path(path).read_bytes())
    except (OSError, ValueError) as exc:
        raise ValueError(f"invalid batch evidence in {path}") from exc
    if "jsonrpc" in doc:
        require(doc["result"]["isError"] is False, "MCP tool failed")
        doc = doc["result"]["structuredContent"]
    require(doc["schema"] == "frob.envelope/1" and doc["verb"] == "sim.run", "wrong envelope")
    require(doc["exit"] == (2 if quarantine else 0), "unexpected refusal or findings")
    ev = doc["evidence"]
    require([ev[k] for k in ("class", "tier", "determinism", "reality", "seed")] ==
            ["Estimated", "batch-cpu", "D2", "no-claim", seed], "wrong evidence scope")
    result = doc["result"]
    for flag in ("execution_authorized", "hardware_safety_signoff", "sim_to_real_certified"):
        require(result[flag] is False, f"{flag} must be false")
    batch = result["batch"]
    q = int(quarantine)
    require(batch["quarantined"] == q and batch["completed"] == count - q, "unexpected outcome totals")
    require(batch["cancelled"] == batch["refused"] == 0, "unexpected lost world")
    require(len(batch["rows"]) == count, "missing or additional row")
    profile, step, ticks = default_profile()
    require(batch["ticks_per_world"] == ticks and batch["step_s"] == step, "wrong horizon")
    require(result["steps"] == (count - q) * ticks, "incorrect completed step count")
    require(batch["contacts"] == sum(row["contacts"] for row in batch["rows"]) > 0, "missing contacts")
    require(batch["contact_profile"]["name"] == profile["name"], "wrong contact profile")
    require(batch["contact_profile"]["failing_laws"] == profile.get("failing_laws", []), "wrong profile laws")
    require(batch["contact_profile"]["defects"] == profile.get("defects", []), "wrong profile defects")
    command = result["recorded_command"]
    require(command[command.index("--contact-profile") + 1] == profile["name"], "wrong recorded profile")
    require(batch["randomization"] == {
        "friction_scale": [0.95, 1.05], "mass_scale": [0.95, 1.05], "velocity_delta": [-0.01, 0.01]
    }, "wrong range defaults")
    wall = batch["wall_s"]
    stepping = batch["stepping_wall_s"]
    require(math.isfinite(wall) and 0 < stepping <= wall and 0 < batch["loading_wall_s"] <= wall,
            "loading or stepping outside the measured run")
    require(math.isclose(batch["world_steps_per_second"] * stepping, result["steps"], rel_tol=1e-10),
            "rate inconsistent with stepping time and completed steps")
    require(math.isfinite(batch["load_average_1m"]) and batch["load_average_1m"] >= 0, "missing load")
    names = {d["design_id"]: d["design"] for d in batch["designs"]}
    # The quarantine lane asserts the denominator separately so a wrong
    # reported total cannot suppress the 63 independent peer comparisons.
    if not quarantine:
        require(batch["population"] == count, "wrong population")
    if count > 1:
        require(len(names) == 8 and set(names.values()) == {f"box{i}.xml" for i in range(8)}, "wrong design set")
    rows = {}
    for row in batch["rows"]:
        model = row["design_id"]
        require(re.fullmatch("m:[a-f0-9]{64}", model), "malformed design id")
        require(row["seed"] == seed and row["episode"] == 0, "wrong address")
        key = (model, row["world"])
        require(key not in rows, "duplicate world address")
        name = names[model]
        failed = quarantine and (name, row["world"]) == ("box1.xml", 5)
        if failed:
            require(row["status"] == "quarantined" and row["first_bad_tick"] == 1, "wrong quarantine address or tick")
            require(row["steps"] == 0 and row["terminal_digest"] == row["initial_digest"], "bad control advanced")
            require(row["final_state_digest"] is None and "non-finite" in row["reason"] and "control" in row["reason"],
                    "missing cause or invented successful digest")
        else:
            require(row["status"] == "completed" and row["steps"] == ticks, "incomplete rollout")
            require(row["first_bad_tick"] is None and row["refusal"] is None, "spurious fault")
            require(re.fullmatch("[a-f0-9]{64}", row["final_state_digest"]), "invalid digest")
            require(row["terminal_digest"] == row["final_state_digest"], "wrong terminal state")
        rows[key] = (name, row)
    if count > 1:
        width = count // len(names)
        require(batch["worlds_per_design"] == width, "wrong worlds per design")
        require(set(rows) == {(ident, w) for ident in names for w in range(width)}, "incomplete address grid")
    return rows


def sample(path, seed):
    rows = checked(path, seed, 64)
    for field in ("friction_scale", "mass_scale"):
        factors = [{r[field] for (_, i), (_, r) in rows.items() if w == i} for w in range(8)]
        require(all(len(v) == 1 for v in factors), f"{field} changed across designs")
        require(len(set.union(*factors)) > 1, f"{field} never varied")
    for design in {name for name, _ in rows.values()}:
        states = {r["initial_digest"] for name, r in rows.values() if name == design}
        require(len(states) == 8, f"worlds did not get distinct initial velocities for {design}")
    addresses = sorted(rows)
    selected = random.Random(int(seed)).sample(addresses, 3)
    for ident, index in selected + [a for a in addresses if a not in selected]:
        name, row = rows[ident, index]
        tag = "sample" if (ident, index) in selected else "coverage"
        print(tag, name, index, ident, row["final_state_digest"], sep="\t")


def compare(reference, candidate, seed, expected, quarantine):
    count = int(expected) + int(quarantine)
    a = checked(reference, seed, count)
    b = checked(candidate, seed, count, quarantine)
    require(a.keys() == b.keys(), "changed address set")
    for key, (name, row) in sorted(a.items()):
        name2, actual = b[key]
        require(name2 == name, "identity moved to another file")
        if actual["status"] == "quarantined":
            require(actual["initial_digest"] == row["initial_digest"], "wrong initial state")
            continue
        print(name, key[1], row["final_state_digest"], actual["final_state_digest"], sep="\t")


if __name__ == "__main__":
    mode, *args = sys.argv[1:]
    if mode == "fixtures":
        fixtures()
    elif mode == "default-profile":
        print(default_profile()[0]["name"])
    elif mode == "ticks":
        print(default_profile()[2])
    elif mode == "sample":
        sample(*args)
    elif mode in ("compare", "quarantine"):
        compare(*args, quarantine=mode == "quarantine")
    elif mode == "request":
        seed, width = args
        print(json.dumps({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
            "name": "sim_run", "arguments": {"tier": "batch-cpu", "designs": [f"box{i}.xml" for i in range(8)],
                "worlds_per_design": int(width), "workers": 4, "seconds": "0.24", "seed": seed,
                "idempotency_key": f"batch-mcp-{width}"},
        }}, separators=(",", ":")))
    elif mode == "solo":
        path, seed, name, ident, world = args
        rows = checked(path, seed, 1)
        actual, row = rows[ident, int(world)]
        require(actual == name, "wrong solo model")
        print(row["final_state_digest"])
    else:
        raise ValueError(mode)

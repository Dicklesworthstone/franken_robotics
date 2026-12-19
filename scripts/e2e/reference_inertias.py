#!/usr/bin/env python3
"""C-03.S8. Exact inertial-frame audit of the checked-in URDF robots."""
from __future__ import annotations

import argparse
from fractions import Fraction as Q
import json
from pathlib import Path
import sys
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[2]
URDF = ROOT / "apps/kitchen_world_wasm/tests/fixtures"
DESIGNS = ROOT / "fixtures/inertia"
ROBOT_FILES = {"g1", "g1-boxes", "optimus", "quad-arm", "spot"}
FIELDS = ("ixx", "iyy", "izz", "ixy", "ixz", "iyz")


def signed_pivots(mass, moments):
    """LDL in the centroidal frame. Translation and rotation are congruences."""
    xx, yy, zz, xy, xz, yz = moments
    half = (xx + yy + zz) / 2
    rows = [
        [half - xx, -xy, -xz, Q(0)],
        [-xy, half - yy, -yz, Q(0)],
        [-xz, -yz, half - zz, Q(0)],
        [Q(0), Q(0), Q(0), mass],
    ]
    out = []
    for j in range(4):
        pivot = rows[j][j]
        out.append(pivot)
        if pivot <= 0:
            break
        for i in range(j + 1, 4):
            for k in range(j + 1, 4):
                rows[i][k] -= rows[i][j] * rows[j][k] / pivot
    return out


def report(robot, body, m, com, inertia, radius=None):
    if len(com) != 3:
        raise ValueError(f"{robot}/{body} invalid centre of mass")
    d = signed_pivots(m, inertia)
    result = dict(robot=robot, body=body, mass_kg=str(m),
                  pivots=list(map(str, d)), s2="pass", s3="not-evaluated")
    if d[-1] <= 0:
        result.update(s2="fail", offending_pivot=len(d)-1,
                      value=str(d[-1]), refusal="FROB-REF-104")
    elif radius is None:
        result["reason"] = "no declared mass envelope"
    else:
        if radius <= 0:
            raise ValueError(f"{robot}/{body} invalid radius")
        needed = sum(x*x for x in com) + sum(inertia[:3]) / (2*m)
        result.update(needed_m2=str(needed), available_m2=str(radius**2),
                      s3="pass" if needed <= radius**2 else "fail")
        if result["s3"] == "fail":
            result["refusal"] = "FROB-REF-106"
    return result


def fixed_markers(root, robot):
    """Recognize the fixed sensor leaves in this corpus, without assuming joint inertia."""
    parents = set()
    incoming = {}
    massive = set()
    for link in root.findall("link"):
        mass = link.find("inertial/mass")
        if mass is not None:
            try:
                if Q(mass.attrib["value"]) > 0:
                    massive.add(link.attrib["name"])
            except (KeyError, ValueError, ZeroDivisionError) as exc:
                raise ValueError(f"{robot}/{link.get('name')} invalid mass: {exc}") from exc
    for joint in root.findall("joint"):
        if len(joint.findall("parent")) != 1 or len(joint.findall("child")) != 1:
            raise ValueError(f"{robot}/{joint.get('name')} expected one parent and one child")
        parent = joint.find("parent").attrib["link"]
        child = joint.find("child").attrib["link"]
        parents.add(parent)
        incoming.setdefault(child, []).append((joint.attrib["type"], parent))
    return {child for child, edges in incoming.items()
            if len(edges) == 1 and edges[0][0] == "fixed"
            and edges[0][1] in massive and child not in parents}


def links(path):
    root = ET.parse(path).getroot()
    found = set()
    if root.tag != "robot" or not root.findall("link"):
        raise ValueError(f"{path} expected a nonempty URDF robot")
    markers = fixed_markers(root, path.stem)
    for link in root.findall("link"):
        name = link.attrib["name"]
        if not name or name in found:
            raise ValueError(f"{path} invalid or duplicate link {name}")
        found.add(name)
        try:
            if len(link.findall("inertial")) != 1:
                raise ValueError("expected one inertial declaration")
            data = link.find("inertial")
            for field in ("mass", "inertia"):
                if len(data.findall(field)) != 1:
                    raise ValueError(f"expected exactly one {field}")
            if len(data.findall("origin")) > 1:
                raise ValueError("ambiguous inertial origin")
            origin = data.find("origin")
            xyz = "0 0 0" if origin is None else origin.get("xyz", "0 0 0")
            m = Q(data.find("mass").attrib["value"])
            inertia = [Q(data.find("inertia").attrib[k]) for k in FIELDS]
            com = [Q(s) for s in xyz.split()]
            if name in markers and m == 0 and not any(inertia) and len(com) == 3:
                yield dict(robot=path.stem, body=name, mass_kg="0",
                           s2="not-applicable", s3="not-applicable",
                           reason="fixed massless leaf with zero inertia")
            else:
                yield report(path.stem, name, m, com, inertia)
        except (AttributeError, KeyError, ValueError, ZeroDivisionError) as exc:
            raise ValueError(f"{path.stem}/{name} invalid inertia: {exc}") from exc


def qty(raw, unit):
    value, label = raw.split()
    if label != unit:
        raise ValueError(f"{raw} requires {unit}")
    return Q(value)


def validate_fixtures():
    """Read actual fbot quantities. A changed unit, tensor or fill must fail."""
    def load(name):
        with (DESIGNS / f"{name}.fbot").open(encoding="utf-8") as stream:
            try:
                data = json.load(stream)
            except json.JSONDecodeError as exc:
                raise ValueError(f"{name}.fbot invalid JSON at line {exc.lineno}") from exc
        if data["schema"] != "frob.design/1":
            raise ValueError(name)
        return data["root"], qty(data["budgets"]["mass_max"], "kg")

    for name, needed, verdict in (("part_in_ball", "3/250", "fail"),
                                  ("shell_equality", "1/100", "pass")):
        body, _ = load(name)
        props = body["mass_properties"]
        m = qty(props["mass"], "kg")
        x = [qty(v, "m") for v in props["com"]]
        tensor = [qty(v, "kg·m^2") for v in props["inertia"]]
        out = report(name, body["body"], m, x, tensor, qty(body["region"]["sphere"], "m"))
        moment = Q(1, 125) if name == "part_in_ball" else Q(1, 150)
        if (body["fill"] != "declared" or m != 1 or any(x)
                or tensor != [moment]*3 + [0]*3 or out["s2"] != "pass"
                or out["s3"] != verdict or out["needed_m2"] != needed
                or out["available_m2"] != "1/100"):
            raise ValueError(f"KA-044/045 mismatch {out}")
        yield out

    for name, expected in (("alu_box_solid", Q(324, 5)), ("alu_box_shell", Q(275967, 80000))):
        body, limit = load(name)
        dims = [qty(v, "m") for v in body["region"]["box"]]
        if (dims != [Q(2, 5), Q(3, 10), Q(1, 5)] or body["material"] != "al-6061-t6"
                or limit != 100):
            raise ValueError(f"{name} incorrect material, edges or mass budget")
        a, b, c = dims
        volume = a*b*c
        if body["fill"] != "solid":
            t = qty(body["fill"]["shell"], "mm") / 1000
            if not 0 < 2*t < min(dims):
                raise ValueError(f"{name} FROB-REF-105 invalid wall")
            volume -= (a-2*t)*(b-2*t)*(c-2*t)
        mass = 2700*volume
        heavy = body["fill"] == "solid" and mass > limit/4
        if mass != expected or heavy != (name == "alu_box_solid"):
            raise ValueError(f"KA-046 {name} {mass} kg expected {expected} kg")
        yield dict(robot=name, body=body["body"], mass_kg=str(mass),
                   refusal="FROB-REF-168" if heavy else None)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--urdf", action="append", type=Path, help="audit an additional URDF")
    args = parser.parse_args()
    paths = sorted(URDF.glob("*.urdf"))
    missing = ROBOT_FILES.difference(p.stem for p in paths)
    if missing:
        raise ValueError(f"missing robot files {sorted(missing)}")
    paths.extend(args.urdf or [])
    failures = count = supports = markers = fixtures = 0
    for path in paths:
        for row in links(path):
            print(json.dumps(row, sort_keys=True))
            failures += row["s2"] == "fail" or row["s3"] == "fail"
            supports += row["s3"] in ("pass", "fail")
            markers += row["s2"] == "not-applicable"
            count += 1
    for finding in validate_fixtures():
        print(json.dumps({"fixture": finding}, sort_keys=True))
        fixtures += 1
    print(json.dumps(dict(robots=len(paths), bodies=count, failed=failures,
                          massless_markers=markers, massive_checks=count-markers,
                          supports_evaluated=supports, fixtures=fixtures), sort_keys=True))
    return 1 if failures else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ET.ParseError, KeyError, ValueError, ZeroDivisionError) as failure:
        sys.exit(f"C-03.S8 audit error: {failure}")

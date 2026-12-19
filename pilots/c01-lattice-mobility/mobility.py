#!/usr/bin/env python3
"""PILOT-C-01. Exact assembly, structural mobility and independent minors."""

import argparse
from fractions import Fraction as Q
from itertools import combinations
import json
from pathlib import Path
import subprocess
import tomllib


ID = "PILOT-C-01"
DOC = "docs/delivery/pilots/marrow-lattice-mobility.md"
PROGRAM = "pilots/c01-lattice-mobility/mobility.py"
REGISTRY = "crates/frob-conformance/registry/pilots.toml"
PLANTS = ("bennett-number", "sarrus-plane")


def require(valid, reason):
    if not valid:
        raise ValueError(reason)


def registration():
    """Never begin an experiment from an uncommitted or changed protocol."""
    def head(path):
        return subprocess.check_output(["git", "show", "HEAD:" + path])

    def load(data):
        row, = [r for r in tomllib.loads(data.decode())["pilot"] if r["id"] == ID]
        results = row.pop("result", [])
        return row, results

    previous, prior = load(head(REGISTRY))
    row, results = load(Path(REGISTRY).read_bytes())
    require(row == previous and results[:len(prior)] == prior, "uncommitted registration")
    require(row["status"] == "registered" and row["gated_beads"] == ["N13-28"]
            and row["fallback"]["kill_gate"] == "KILL-MARROW-LATTICE", "scope")
    require(Path(__file__).resolve() == Path(PROGRAM).resolve(), "wrong measuring tool")
    for record, field, path, pin in [
        (row["tool"], "name", PROGRAM, "pin"),
        (row["protocol"], "path", DOC, "blake3"),
    ]:
        require(record[field] == path and Path(path).read_bytes() == head(path), path)
        digest = subprocess.check_output(["b3sum", "--no-names", path], text=True).strip()
        require(record[pin] == "blake3:" + digest, "wrong pin for " + path)
    return {"protocol": row["protocol"]["blake3"], "tool": row["tool"]["pin"],
            "prior": results[0]["receipt"] if results else None}


def dot(x, y):
    return sum((a * b for a, b in zip(x, y, strict=True)), Q())


def cross(a, b):
    x, y, z = a
    i, j, k = b
    return (y*k - z*j, z*i - x*k, x*j - y*i)


def transpose(rows):
    return tuple(zip(*rows, strict=True))


def multiply(a, b):
    cols = transpose(b)
    return tuple(tuple(dot(row, col) for col in cols) for row in a)


def identity(n):
    return tuple(tuple(Q(i == j) for j in range(n)) for i in range(n))


X, Y, Z = identity(3)
I = identity(4)


def motion(r, p=(0, 0, 0)):
    return tuple(row + (Q(d),) for row, d in zip(r, p, strict=True)) + (I[3],)


def inverse(h):
    r = transpose(tuple(row[:3] for row in h[:3]))
    p = transpose(h)[3][:3]
    return motion(r, tuple(-dot(row, p) for row in r))


def circle(t):
    t = Q(t)
    return (1-t*t)/(1+t*t), 2*t/(1+t*t)


def rotation(axis, c, s):
    if axis == X:
        return ((1, 0, 0), (0, c, -s), (0, s, c))
    if axis == Y:
        return ((c, 0, s), (0, 1, 0), (-s, 0, c))
    require(axis == Z, "unknown axis")
    return ((c, -s, 0), (s, c, 0), (0, 0, 1))


def limb(steps):
    """Each step starts at the joint, with its fixed link after the rotation."""
    h = I
    screws = []
    for axis, angle, link in steps:
        z = tuple(dot(r[:3], axis) for r in h[:3])
        p = transpose(h)[3][:3]
        screws.append(z + cross(p, z))
        h = multiply(multiply(h, motion(rotation(axis, *angle))), link)
    return h, tuple(screws)


def sarrus(t, a=1, b=1):
    c, s = circle(t)

    def arm(axis, sign, side):
        offsets = [tuple(a*v for v in side[:2]) + (b,),
                   tuple(-a*v for v in side[:2]) + (b,), (0, 0, 0)]
        angles = [(c, sign*s), (c*c-s*s, -sign*2*s*c), (c, sign*s)]
        return limb((axis, u, motion(identity(3), p))
                    for u, p in zip(angles, offsets, strict=True))

    left, first = arm(X, 1, Y)
    right, second = arm(Y, -1, X)
    return multiply(left, inverse(right)), (first, second)


def fourbar(t):
    c, s = circle(t)
    h, rows = limb((Z, (c, sign*s), motion(identity(3), (l, 0, 0)))
                   for sign, l in [(1, 5), (-1, 13), (1, -5), (-1, -13)])
    return h, (rows[:2], rows[2:])


def bennett(u, first=3, offsets=(0, 0, 0, 0), relation=5):
    a, b = circle(u), circle(Q(relation)/u)
    alpha, beta = (Q(4, 5), Q(3, 5)), (Q(-3, 5), Q(-4, 5))
    links = [(a, first, alpha), (b, 4, beta), (a, 3, alpha), (b, 4, beta)]
    h, rows = limb((Z, angle, motion(rotation(X, *twist), (length, 0, d)))
                   for (angle, length, twist), d in zip(links, offsets, strict=True))
    return h, (rows[:2], rows[2:])


def admit(assembly):
    loop, limbs = assembly
    if loop != I:
        raise ValueError(f"loop does not close: {loop!r}")
    return limbs


def determinant(square):
    """Laplace expansion, independent of elimination in the lattice."""
    if not square:
        return Q(1)
    value = Q()
    for j, c in enumerate(square[0]):
        if c:
            minor = tuple(row[:j] + row[j+1:] for row in square[1:])
            value += (-1)**j * c * determinant(minor)
    return value


def jacobian(rows):
    jac = transpose(rows)
    for size in range(min(6, len(rows)), 0, -1):
        for r in combinations(range(6), size):
            for c in combinations(range(len(rows)), size):
                value = determinant(tuple(tuple(jac[i][j] for j in c) for i in r))
                if value:
                    return {"rank": size, "minor": value, "rows": r, "columns": c,
                            "mobility": len(rows) - size}
    raise ValueError("all screws zero")


def basis(rows):
    """Unique reduced row basis over Q."""
    a = list(rows)
    rank = 0
    for k in range(6):
        i = next((j for j in range(rank, len(a)) if a[j][k]), None)
        if i is None:
            continue
        a[rank], a[i] = a[i], a[rank]
        pivot = tuple(Q(x)/a[rank][k] for x in a[rank])
        for j, row in enumerate(a):
            if row[k]:
                a[j] = tuple(x - row[k]*y for x, y in zip(row, pivot, strict=True))
        a[rank] = pivot
        rank += 1
    return tuple(a[:rank])


def annihilator(rows):
    reduced = basis(rows)
    leading = {next(i for i, x in enumerate(row) if x): row for row in reduced}
    return tuple(tuple(-leading[i][j] if i in leading else Q(i == j) for i in range(6))
                 for j in range(6) if j not in leading)


def meet(a, b):
    return basis(annihilator(annihilator(a) + annihilator(b)))


def bracket(a, b):
    u, v = cross(a[:3], b[3:]), cross(b[:3], a[3:])
    return cross(a[:3], b[:3]) + tuple(x-y for x, y in zip(u, v, strict=True))


def closure(rows):
    span = basis(rows)
    while len(span) < 6:
        extended = basis(span + tuple(bracket(a, b) for a, b in combinations(span, 2)))
        if len(extended) == len(span):
            break
        span = extended
    return span


def join_rows(limbs):
    return tuple(row for arm in limbs for row in arm)


def lattice(limbs, plant=None):
    rows = join_rows(limbs)
    total = closure(rows)
    if len(total) < 6 and len(basis(rows)) == len(total):
        return {"rule": "single", "dimension": len(total), "value": len(rows)-len(total)}
    left, right = map(closure, limbs)
    common = meet(left, right)
    dims = (len(left), len(right))
    filled = tuple(len(basis(arm)) == d for arm, d in zip(limbs, dims, strict=True))
    evidence = {"dimensions": dims, "filled": filled, "intersection": common}
    if plant == "bennett-number" and dims == (6, 6):
        return dict(evidence, rule="planted-closed", dimension=3, value=len(rows)-3)
    if plant == "unfilled-meet":
        return dict(evidence, rule="planted-unfilled-meet", value=len(common))
    if not all(filled) or max(dims) == 6:
        return dict(evidence, rule="unfilled", value="undecided")
    dimension = 2 if plant == "sarrus-plane" else len(common)
    return dict(evidence, rule="limbs", dimension=dimension,
                value=dimension+len(rows)-sum(dims))

def compensated_pose():
    baseline = join_rows(admit(bennett(1)))
    axes = transpose(tuple(s[:3] for s in baseline[:3]))
    c, s = circle(1)
    rhs = (-c/10, -s/10, Q())
    denominator = determinant(axes)
    require(denominator != 0, "singular angular minor")
    offsets = tuple(determinant(tuple(row[:j] + (x,) + row[j+1:]
                                     for row, x in zip(axes, rhs, strict=True))) / denominator
                    for j in range(3)) + (Q(),)
    changed = bennett(1, Q(31, 10), offsets)
    screws = join_rows(admit(changed))
    require([i for i, pair in enumerate(zip(screws, baseline, strict=True))
             if pair[0] != pair[1]] == [1], "compensation changed unintended axes")
    return dict(offsets=offsets, first_length=Q(31, 10), loop=changed[0], screws=screws,
                **jacobian(screws))


def rejected(assembly):
    try:
        admit(assembly)
    except ValueError as exc:
        return str(exc).startswith("loop does not close:")
    return False


ANGLES = tuple(map(Q, ["-1/4", "-1/8", "0", "1/8", "1/4"]))
CASES = {
    "sarrus": (sarrus, ANGLES, 0, 5, 1),
    "sarrus345": (lambda t: sarrus(t, 3, 4), ANGLES, 0, 5, 1),
    "bennett": (bennett, (-3, -1, 1, 2, 4), -2, 3, "undecided"),
    "fourbar": (fourbar, tuple(map(Q, ["1/3", "1/2", "2/3", "3/4", "1"])), -2, 3, 1),
}


def compare(name, expected, structural, mobility):
    if name == "bennett" and structural != "undecided":
        return "number-on-bennett"
    if structural != "undecided" and structural != mobility:
        return "rank-disagreement"
    if structural != expected:
        return "unexpected-abstention"
    return None


def sample(name, t, plant):
    make, _, expected_count, expected_rank, expected = CASES[name]
    assembly = make(t)
    limbs = admit(assembly)
    rows = join_rows(limbs)
    decision = lattice(limbs, plant)
    reference = jacobian(rows)
    joints = links = len(rows)
    count = 6 * (links - 1 - joints) + joints
    failure = compare(name, expected, decision["value"], reference["mobility"])
    if count != expected_count or reference["rank"] != expected_rank:
        failure = "count-or-rank"
    return dict(parameter=t, closure=assembly[0], closed=True, screws=rows, count=count,
                lattice=decision, failure=failure, **reference)


def controls(results, compensated):
    arm_a, arm_b = admit(sarrus(0))
    xy = identity(6)
    three = (xy[0], xy[4], xy[5]), (xy[1], xy[3], xy[5])
    tests = {}
    for name, poses in results.items():
        tests["closure_exact_" + name] = all(p["closure"] == I for p in poses)
        tests["rank_mobility_" + name] = all(p["mobility"] == 1 for p in poses)
    tests["rank_values"] = all(p["rank"] == CASES[key][3] and p["minor"] != 0
                               for key, poses in results.items() for p in poses)
    tests["sample_admission"] = (rejected(bennett(1, relation=6))
                                 and all(len({p["screws"] for p in poses}) == 5
                                         for poses in results.values()))
    tests["planar_gliding_span_closed"] = all(basis(a) == closure(a) and len(basis(a)) == 3
                                              for a in (arm_a, arm_b))
    tests["closure_dimensions"] = (closure(arm_a), closure(arm_b)) == three
    tests["intersection_dimension_sarrus"] = meet(arm_a, arm_b) == (xy[5],)
    pairs = [pair for p in results["bennett"] for pair in
             zip(p["screws"], p["screws"][1:] + p["screws"][:1], strict=True)]
    tests["bennett_no_closed_pair"] = all(len(basis(pair + (bracket(*pair),))) == 3
                                          for pair in pairs)
    tests["bennett_closure_is_everything"] = all(len(closure(pair)) == 6 for pair in pairs)
    tests["parallelogram_planar"] = all(closure(p["screws"]) == (xy[2], xy[3], xy[4])
                                       for p in results["fourbar"])
    tests["single_length_edit_rejected"] = all(rejected(bennett(u, Q(31, 10)))
                                               for u in CASES["bennett"][1])
    tests["perturbed_bennett_rank_4"] = (compensated["loop"] == I
                                        and compensated["rank"] == 4
                                        and compensated["mobility"] == 0)
    tests["second_sarrus_instance_same_answers"] = all(
        (a["count"], a["rank"], a["lattice"]["value"]) ==
        (b["count"], b["rank"], b["lattice"]["value"])
        for a, b in zip(results["sarrus"], results["sarrus345"], strict=True))
    tests["wrong_unfilled_intersection"] = all(
        lattice(admit(bennett(p["parameter"])), "unfilled-meet")["value"] == 6 != p["mobility"]
        for p in results["bennett"])
    tests["cx_019_count"] = all(p["count"] != p["mobility"]
                                for poses in results.values() for p in poses)
    tests["flag_bennett_number"] = all(
        compare("bennett", "undecided", lattice(admit(bennett(p["parameter"])),
                                                "bennett-number")["value"], p["mobility"])
        == "number-on-bennett" for p in results["bennett"])
    tests["flag_sarrus_plane"] = all(
        compare("sarrus", 1, lattice(admit(sarrus(p["parameter"])), "sarrus-plane")["value"],
                p["mobility"]) == "rank-disagreement" for p in results["sarrus"])
    return tests


def measure(plant):
    results = {}
    findings = []
    for name, (_, params, _, _, _) in CASES.items():
        poses = results[name] = []
        for i, t in enumerate(params):
            try:
                pose = sample(name, t, plant)
            except ValueError as exc:
                findings.append(dict(linkage=name, sample=i, parameter=t, reason=str(exc)))
                continue
            poses.append(pose)
            if pose["failure"]:
                findings.append(dict(linkage=name, sample=i, parameter=t, reason=pose["failure"]))
    report = {"pilot": ID, "plant": plant, "cases": results, "findings": findings}
    try:
        compensation = compensated_pose()
        report["reassembled_bennett"] = compensation
        tests = controls(results, compensation)
        report["controls"] = tests
        findings.extend({"control": key} for key, passed in tests.items() if not passed)
    except ValueError as exc:
        findings.append({"control": "assembly", "reason": str(exc)})
    report["verdict"] = "falsifier-holds" if findings else "falsifier-rejected"
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--test", action="store_true")
    modes.add_argument("--check", action="store_true")
    modes.add_argument("--plant", choices=PLANTS)
    args = parser.parse_args()
    pins = registration()
    if args.check:
        record = pins
    else:
        record = measure(args.plant)
        if args.test:
            require(not record["findings"], record["findings"])
            record = {"tests": record["controls"], "count": len(record["controls"])}
        else:
            record.update(protocol=pins["protocol"], tool=pins["tool"])
    print(json.dumps(record, default=str, allow_nan=False, sort_keys=True, separators=(",", ":")))


if __name__ == "__main__":
    main()

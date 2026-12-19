#!/usr/bin/env python3
"""KA-258. Closed-form finite-group characters, independent of the learner.

# inputs: none (analytic characters on words in the named generators)
For each word use the trace of the defining action and the characters of
a cyclic group, its induction to a dihedral group, or the S4 character
table. Expand roots in the power basis by solving the trace pairing over
the rationals. No class-algebra splitting or polynomial reduction is
used. A word [a,b] applies generator a first, i.e. represents b*a.
"""
import argparse
import hashlib
import itertools
import json
import math
import platform
from collections import defaultdict
from datetime import UTC, datetime
from fractions import Fraction
from functools import cache
from pathlib import Path


def require(condition, message):
    if not condition:
        raise ValueError(message)


@cache
def trace(order, k):
    # The trace of z^k over the primitive roots. Subtract all the proper
    # orders from the sum over the full set of order-th roots.
    return (order if k % order == 0 else 0) - sum(
        trace(d, k) for d in range(1, order) if order % d == 0
    )


@cache
def powers(order):
    """Coordinates for each z^k from Tr(z^-j * z^k), by exact elimination."""
    degree = trace(order, 0)
    rows = [[Fraction(trace(order, i - j)) for i in range(order)]
            for j in range(degree)]
    for k in range(degree):
        pivot = rows[k][k]
        rows[k] = [v / pivot for v in rows[k]]
        for j in range(degree):
            if j != k:
                rows[j] = [v - rows[j][k] * c for v, c in zip(rows[j], rows[k])]
    cols = list(zip(*rows))
    require(all(v.denominator == 1 for col in cols for v in col),
            f"nonintegral power basis for order {order}")
    return [tuple(map(int, col)) for col in cols]


def exact(order, frequencies):
    basis = powers(order)
    sums = [0] * len(basis[0])
    for k in frequencies:
        for i, c in enumerate(basis[k % order]):
            sums[i] += c
    terms = []
    for i, c in enumerate(sums):
        if c == 0:
            continue
        term = str(abs(c))
        if i:
            term = ("" if abs(c) == 1 else term + "*") + ("z" if i == 1 else f"z^{i}")
        terms.append(("-" if c < 0 else "+" if terms else "") + term)
    return "".join(terms) or "0"


def polygons(n, dihedral, double):
    """Entries are (label, degree, type, frequencies in the common period)."""
    e = math.lcm(n, 2 if (dihedral or double) else 1)
    for b, s, k in itertools.product(range(1 + double), range(1 + dihedral), range(n)):
        word = [1 + int(dihedral)] * b + [1] * s + [0] * k
        orbit = (b, s, (k % math.gcd(2, n) if s else min(k, -k % n)) if dihedral else k)
        fixed = sum(((-1 if s else 1) * i + k) % n == i for i in range(n))
        natural = (0 if b else (1 + double) * fixed) * (-1 if s and n <= 2 else 1)
        # A valid sign character: twisting an odd cyclic generator alone
        # would violate r^n = 1, so C_odd has no nontrivial twist.
        twist = s if dihedral else b if double else k if n % 2 == 0 else 0
        reps = {"natural": natural, "signed": (-1)**twist * natural}
        chars = []
        for parity in range(1 + double):
            shift = (e // 2) * b * parity
            if not dihedral:
                for j in range(n):
                    chars.append((f"r{j}.{parity}", 1, int(2*j % n == 0),
                                  [shift + k*j*(e//n)]))
            else:
                for r, f in itertools.product(range(math.gcd(2, n)), range(2)):
                    chars.append((f"line{r}{f}.{parity}", 1, 1,
                                  [shift + (k*r+s*f)*(e//2)]))
                for j in range(1, (n+1)//2):
                    x = k*j*(e//n)
                    chars.append((f"plane{j}.{parity}", 2, 1,
                                  [] if s else [shift+x, shift-x]))
        yield e, orbit, word, reps, chars


def symmetric():
    # Class order e, (12), (12)(34), (123), (1234).
    types = [(1,1,1,1), (1,1,2), (2,2), (1,3), (4,)]
    rows = {"trivial": (1,1,1,1,1), "sign": (1,-1,1,1,-1), "pairs": (2,0,2,-1,0),
            "standard": (3,1,-1,0,-1), "twisted": (3,-1,-1,0,1)}
    for perm in itertools.permutations(range(4)):
        free = set(range(4))
        cycles = []
        while free:
            i, size = min(free), 0
            while i in free:
                free.remove(i)
                i, size = perm[i], size+1
            cycles.append(size)
        col = types.index(tuple(sorted(cycles)))
        # Adjacent swaps t_i = r^i (01) r^-i by insertion sort.
        p, word = list(perm), []
        for j in range(4):
            i = p.index(j)
            while i > j:
                i -= 1
                p[i], p[i+1] = p[i+1], p[i]
                word += [1] * (-i % 4) + [0] + [1] * i
        # Right multiplication sorted perm into the identity, so in
        # application order the same involutions give perm.
        x = list(range(4))
        for g in word:
            x = [[1,0,2,3][v] if g == 0 else (v+1) % 4 for v in x]
        require(tuple(x) == perm, f"incorrect S4 representative for {perm}")
        fixed = cycles.count(1)
        reps = {"natural": fixed, "signed": fixed * rows["sign"][col],
                "subsets": math.comb(fixed, 2) + cycles.count(2)}
        chars = [(label, row[0], 1, [0 if row[col] > 0 else 6]*abs(row[col]))
                 for label, row in rows.items()]
        yield 12, col, word, reps, chars


def table(family, elements):
    classes = {}
    rows = {}
    traces = defaultdict(int)
    size = 0
    for e, orbit, word, reps, chars in elements:
        size += 1
        first = orbit not in classes
        c = classes.setdefault(orbit, {"word": word, "size": 0, "index": len(classes)})
        c["size"] += 1
        for label, degree, indicator, frequencies in chars:
            row = rows.setdefault(label, {"label": label, "degree": degree,
                                         "indicator": indicator, "values": []})
            value = exact(e, frequencies)
            if first:
                row["values"].append(value)
            require(row["values"][c["index"]] == value,
                    f"{family} {label} varies on class {orbit}")
            for name, t in reps.items():
                traces[name, label] += t * sum(trace(e, k) for k in frequencies)
    require(len(rows) == len(classes), f"{family} class count")
    require(size == sum(r["degree"]**2 for r in rows.values()), f"{family} degrees")
    for label, row in rows.items():
        for name in reps:
            m, rem = divmod(traces[name, label], size * trace(e, 0))
            require(rem == 0 and m >= 0, f"{family} {label} invalid multiplicity")
            row[name] = [m, row["degree"] * m]
    for name in reps:
        dimension = 6 if name == "subsets" else 4 if family == "S4" else npoints(family)
        require(sum(r[name][1] for r in rows.values()) == dimension,
                f"{family} {name} rank sum")
    return {"family": family, "exponent": e, "order": size,
            "classes": list(classes.values()), "rows": list(rows.values())}


def npoints(family):
    base, suffix, _ = family.partition("x")
    return int(base[1:]) * (2 if suffix else 1)


def families():
    for n, d, x in itertools.product(range(1,13), (False,True), (False,True)):
        name = ("D" if d else "C") + str(n) + ("xC2" if x else "")
        yield name, table(name, polygons(n,d,x))
    yield "S4", table("S4", symmetric())


def encode(record):
    return (json.dumps(record, sort_keys=True, separators=(",", ":")) + "\n").encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path, help="directory for all 49 JSON files")
    parser.add_argument("--pin", required=True, help="installed Python version")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    version = platform.python_version()
    print("Python", version)
    if version != args.pin:
        parser.error(f"expected {args.pin}, got {version}")
    script = {"path": "tools/oracle/characters.py",
              "sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest()}
    captured = datetime.now(UTC).date().isoformat()
    fixtures = dict(families())
    require(len(fixtures) == 49, "missing gate presentation")
    if not args.check:
        args.out.mkdir(parents=True, exist_ok=True)
    for name, payload in fixtures.items():
        path = args.out / (name + ".json")
        if args.check:
            original = path.read_bytes()
            try:
                captured = json.loads(original)["captured"]
            except (KeyError, ValueError, TypeError) as error:
                raise SystemExit(f"{path}: invalid oracle header: {error}") from error
        record = {"kind":"oracle", "oracle":"KA-258/analytic", "status":"active",
                  "pin":args.pin, "captured":captured, "script":script, "inputs":[],
                  "units":"z=exp(2*pi*i/exponent), multiplicity and projector rank",
                  "tolerance_note":"exact, no rounding", "payload":payload,
                  "bytes_sha256":"0"*64}
        record["bytes_sha256"] = hashlib.sha256(encode(record)).hexdigest()
        if args.check:
            if encode(record) != original:
                raise SystemExit(f"{path}: oracle identity or mathematical value differs")
        else:
            with path.open("xb") as out:
                out.write(encode(record))
    print("KA-258", len(fixtures), "presentations")


if __name__ == "__main__":
    main()

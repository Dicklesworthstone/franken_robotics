#!/usr/bin/env python3
"""N13-29. Enclose the inertia geodesic and compare both sides of a frame change."""
from dataclasses import dataclass
from fractions import Fraction as Q
import json
from math import isqrt
from pathlib import Path
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[3]
PILOT = "PILOT-MARROW-03"
DOCUMENT = "docs/delivery/pilots/marrow-inertia-geodesic.md"
BITS = 200
SCALE = 1 << BITS
FORWARD = tuple(range(1, 11))
BACKWARD = (11, 12, 13, 14, 15, 16, 18, 20, 25, 30)


def pin(path):
    return "blake3:" + subprocess.check_output(
        ["b3sum", "--no-names", path], text=True).strip()


def registration():
    path = ROOT / "crates/frob-conformance/registry/pilots.toml"
    with path.open("rb") as source:
        row, = (r for r in tomllib.load(source)["pilot"] if r["id"] == PILOT)
    script = Path(__file__).resolve()
    digest = pin(script)
    doc = ROOT / DOCUMENT
    if (row["bead"] != "N13-29" or row["gated_beads"] != ["N13-30"]
            or row["fallback"]["kill_gate"] != "KILL-MARROW-INERTIA"
            or row["tool"] != dict(name=str(script.relative_to(ROOT)), pin=digest, site="host")
            or row["protocol"]["path"] != DOCUMENT or row["protocol"]["blake3"] != pin(doc)
            or not row["protocol"]["frozen"] or not row["protocol"]["ledger_seq"]
            or digest not in doc.read_text(encoding="utf-8")):
        raise ValueError("unregistered or changed inertia experiment")
    return row


def tenth_root(n):
    """floor(n**(1/10)), using only integer comparisons."""
    low, high = 0, 1 << ((n.bit_length() + 9) // 10)
    while high - low > 1:
        middle = (low + high) // 2
        if middle**10 <= n:
            low = middle
        else:
            high = middle
    return low


@dataclass(frozen=True)
class Interval:
    """Closed interval with endpoints in integer multiples of 2**-200."""
    lo: int
    hi: int

    def __post_init__(self):
        if self.lo > self.hi:
            raise ArithmeticError("empty interval")

    def __add__(self, other):
        return Interval(self.lo + other.lo, self.hi + other.hi)

    def __sub__(self, other):
        return Interval(self.lo - other.hi, self.hi - other.lo)

    def __mul__(self, other):
        products = [a*b for a in (self.lo, self.hi) for b in (other.lo, other.hi)]
        return Interval(min(products) // SCALE, -(-max(products) // SCALE))

    def __truediv__(self, other):
        if other.lo <= 0:
            raise ArithmeticError("expected a strictly positive divisor")
        return self * Interval(SCALE**2 // other.hi, -(-SCALE**2 // other.lo))

    def sqrt(self):
        if self.lo < 0:
            raise ArithmeticError("negative radicand")
        u = isqrt(self.hi * SCALE)
        return Interval(isqrt(self.lo * SCALE), u + (u*u < self.hi * SCALE))

    def power(self, k):
        """Raise a nonnegative interval to k/10, rounding *each* root outwards."""
        if self.lo < 0 or k <= 0:
            raise ArithmeticError("power outside the registered domain")
        # For y = (x/SCALE)^(k/10) * SCALE, compare y^10 * SCALE^k
        # with x^k * SCALE^10. Floor before the integer root is exact.
        den = SCALE**k
        lower = self.lo**k * SCALE**10
        upper = self.hi**k * SCALE**10
        lo = tenth_root(lower // den)
        hi = tenth_root(upper // den)
        return Interval(lo, hi + (hi**10 * den < upper))

    def contains(self, value):
        return self.lo <= value * SCALE <= self.hi

    def overlaps(self, other):
        return self.lo <= other.hi and other.lo <= self.hi

    def bounds(self):
        return [str(self.lo), str(self.hi)]


def enclose(q):
    v = Q(q) * SCALE
    return Interval(v.numerator // v.denominator, -(-v.numerator // v.denominator))


ZERO, ONE, TWO, FOUR = map(enclose, (0, 1, 2, 4))

def box(mass, lengths):
    return tuple(mass * side**2 / 12 for side in lengths) + (Q(mass),)


A = box(1, (Q(1, 5), Q(1, 10), Q(1, 10)))
B = box(4, (Q(1, 10), Q(1, 5), Q(1, 5)))
OFFSET = Q(1, 20)


def shifted(values):
    x, y, z, mass = values
    c = enclose(OFFSET) if isinstance(mass, Interval) else OFFSET
    return x + c*c*mass, c*mass, y, z, mass


# The offset mixes only x and the homogeneous coordinate. Store the
# nontrivial block in row-major order. The other directions are scalars.
def block(p):
    return p[0], p[1], p[1], p[4]


def mul(a, b):
    return tuple(a[i]*b[j] + a[i+1]*b[j+2] for i in (0, 2) for j in (0, 1))


def square_root(a):
    """Cayley-Hamilton gives sqrt(A) = (A + sqrt(det A) I)/sqrt(tr A + 2 sqrt(det A))."""
    x, xy, yx, y = a
    s = (x*y - xy*yx).sqrt()
    d = (x + y + TWO*s).sqrt()
    return (x+s)/d, xy/d, yx/d, (y+s)/d


def inverse(a):
    x, xy, yx, y = a
    det = x*y - xy*yx
    return y/det, (ZERO-xy)/det, (ZERO-yx)/det, x/det


def power(a, k):
    """Interpolate the power on the two distinct eigenvalues of this SPD block."""
    x, xy, yx, y = a
    gap = ((x-y)*(x-y) + FOUR*xy*yx).sqrt()
    lo, hi = (x+y-gap)/TWO, (x+y+gap)/TWO
    if lo.lo <= 0 or gap.lo <= 0:
        raise ArithmeticError("unresolved positive, distinct spectrum")
    low_power = lo.power(k)
    slope = (hi.power(k) - low_power) / gap
    return (low_power + slope*(x-lo), slope*xy, slope*yx, low_power + slope*(y-lo))


def matrix_geodesic(a, b, k):
    """Read only shifted inputs. Do not unshift to evaluate the left side."""
    a, b = tuple(map(enclose, a)), tuple(map(enclose, b))
    root = square_root(block(a))
    inv = inverse(root)
    relative = mul(mul(inv, block(b)), inv)
    x, xy, yx, mass = mul(mul(root, power(relative, k)), root)
    if not xy.overlaps(yx):
        raise ArithmeticError("asymmetric matrix power")
    yz = [a[i]*(b[i]/a[i]).power(k) for i in (2, 3)]
    return x, Interval(min(xy.lo, yx.lo), max(xy.hi, yx.hi)), *yz, mass


def diagonal(a, b, k):
    return tuple(enclose(x)*enclose(y/x).power(k) for x, y in zip(a, b, strict=True))


def leading(values):
    minor = ONE if isinstance(values[0], Interval) else Q(1)
    result = []
    for x in values:
        minor *= x
        result.append(minor)
    return result


def transported_minors(values):
    x, cross, y, z, mass = values
    return x, x*y, x*y*z, y*z*(x*mass - cross*cross)


def decimal_floor(value):
    """Short downward decimal for the log only. Receipts retain exact bounds."""
    base = 10**24
    n = value * base // 1
    return f"{'-' if n < 0 else ''}{abs(n)//base}.{abs(n)%base:024d}"


def transport(k, curve):
    lhs = matrix_geodesic(shifted(A), shifted(B), k)
    rhs = shifted(curve)
    width = max(v.hi - v.lo for v in (*lhs, *rhs))
    minors = transported_minors(lhs)
    common = all(a.overlaps(b) for a, b in zip(lhs, rhs, strict=True))
    if k in (5, 10):
        exact = shifted((Q(1, 300),)*3 + (Q(2),) if k == 5 else B)
        common &= all(v.contains(q) for side in (lhs, rhs)
                      for v, q in zip(side, exact, strict=True))
    return dict(lhs=[x.bounds() for x in lhs], rhs=[x.bounds() for x in rhs],
                width=str(width), overlaps=common, narrow=width < 1 << (BITS - 150),
                minors=[x.bounds() for x in minors], positive=all(x.lo > 0 for x in minors))


def sample(k, reverse):
    a, b = (B, A) if reverse else (A, B)
    t = Q(k, 10)
    curve = diagonal(a, b, k)
    straight = [x + t*(y-x) for x, y in zip(a, b, strict=True)]
    minors = leading(curve)
    line_minors = leading(straight)
    result = dict(t=str(t), reverse=reverse, diagonal=[x.bounds() for x in curve],
                  minors=[m.bounds() for m in minors], positive=all(m.lo > 0 for m in minors),
                  euclidean=list(map(str, straight)), linear_minors=list(map(str, line_minors)),
                  min_lower=decimal_floor(Q(min(m.lo for m in minors), SCALE)),
                  linear_min=decimal_floor(min(line_minors)))
    if not reverse:
        result["transport"] = transport(k, curve)
    return result


def experiment():
    forward = [sample(k, False) for k in FORWARD]
    backward = [sample(k, True) for k in BACKWARD]
    zero_times = [B[i]/(B[i]-A[i]) for i in (1, 3)]
    exact_mid = (Q(1, 300),)*3 + (Q(2),)
    midpoint = all(v.contains(q) for v, q in zip(diagonal(A, B, 5), exact_mid, strict=True))
    # The off-diagonal control applies scalar interpolation componentwise
    # to the five nonzeros of the shifted pair, including the xx entry.
    wrong = diagonal(shifted(A), shifted(B), 5)
    planted = not wrong[0].overlaps(enclose(shifted(exact_mid)[0]))
    if not planted or zero_times != [Q(16, 15), Q(4, 3)]:
        raise ArithmeticError("missing entrywise or linear extrapolation control")
    for row in backward:
        t = Q(row["t"])
        diag = list(map(Q, row["euclidean"]))
        if not (diag[0] > 0 > diag[1] == diag[2] and (diag[3] < 0) == (t > zero_times[1])):
            raise ArithmeticError("linear extrapolation control did not cross as predicted")
    passed = (midpoint and all(p["positive"] for p in forward + backward)
              and all(p["transport"][field] for p in forward
                      for field in ("positive", "overlaps", "narrow")))
    return dict(pilot=PILOT, fractional_bits=BITS, forward=forward, backward=backward,
                midpoint=midpoint, zero_times=list(map(str, zero_times)),
                wrong_midpoint_xx=wrong[0].bounds(), entrywise_detected=planted,
                verdict="falsifier-rejected" if passed else "falsifier-holds")


if __name__ == "__main__":
    record = registration()
    if sys.argv[1:] == ["--check"]:
        print(record["tool"]["pin"])
    elif not sys.argv[1:]:
        receipt = experiment()
        receipt.update(protocol=record["protocol"]["blake3"], script=record["tool"]["pin"])
        print(json.dumps(receipt, sort_keys=True, separators=(",", ":"), allow_nan=False))
    else:
        sys.exit("usage: geodesic.py [--check]")

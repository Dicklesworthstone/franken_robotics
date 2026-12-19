"""N13-23. Exact host-only Reynolds pilot, independent of frob-algebra."""

from fractions import Fraction
from functools import lru_cache
import json
from pathlib import Path
import subprocess
import sys
import tomllib
import unittest


ROOT = Path(__file__).resolve().parents[3]
PILOT = "PILOT-MARROW-01"
PREDICTED = (3, 4, 4, 12, 4, 2)
NAMES = ("cyclic", "quadruped", "radial", "regular", "signed", "axial_to_polar")


def digest(path):
    return subprocess.check_output(
        ["b3sum", "--no-names", str(path)], text=True
    ).strip()


def registration():
    registry = ROOT / "crates/frob-conformance/registry/pilots.toml"
    with registry.open("rb") as stream:
        records = [r for r in tomllib.load(stream)["pilot"] if r["id"] == PILOT]
    record, = records
    protocol = record["protocol"]
    script_hash = digest(Path(__file__))
    doc = ROOT / "docs/delivery/pilots/marrow-blocks.md"
    if (protocol["path"] != str(doc.relative_to(ROOT))
            or protocol["blake3"] != "blake3:" + digest(doc)
            or record["tool"]["pin"] != "blake3:" + script_hash
            or script_hash not in doc.read_text(encoding="utf-8")
            or record["gated_beads"] != ["BD-325"] or record["tier"] != "F"
            or not protocol["frozen"] or not protocol["ledger_seq"]):
        raise ValueError("unregistered or changed protocol")
    return record


def signed_matrix(dest, signs=None):
    """Matrix on columns. The j-th basis vector becomes signs[j] e_dest[j]."""
    n = len(dest)
    if sorted(dest) != list(range(n)):
        raise ValueError("not a permutation")
    signs = (1,) * n if signs is None else signs
    if len(signs) != n or not set(signs) <= {1, -1}:
        raise ValueError("invalid sign")
    return tuple(tuple(signs[j] if dest[j] == i else 0 for j in range(n)) for i in range(n))


def dihedral(n, regular=False, rotations_only=False):
    # (k,b) acts by i -> k + (-1)^b i. In the regular case the point
    # being acted on is itself a group element (i,c).
    for b in range(1 if rotations_only else 2):
        for k in range(n):
            dest = [((k + (-1)**b * i) % n) + n * (b ^ c if regular else 0)
                    for c in range(2 if regular else 1) for i in range(n)]
            matrix = signed_matrix(dest)
            yield matrix, matrix


def quadruped(copies=1, signed=False):
    for mask in (0, 1, 2, 3):
        sign = -1 if signed and mask in (1, 2) else 1
        dest = [i ^ mask for i in range(4 * copies)]
        matrix = signed_matrix(dest, [sign] * len(dest))
        yield matrix, matrix


def parity(drop_determinant=False):
    for x, y in ((1, 1), (1, -1), (-1, 1), (-1, -1)):
        polar = (x, y, 1)
        axial = polar if drop_determinant else tuple(x * y * a for a in polar)
        yield signed_matrix(range(3), axial), signed_matrix(range(3), polar)


def reynolds(actions):
    """Exact columns of X -> mean_g B(g) X A(g)^T, in row-major order."""
    pairs = tuple(actions)
    m, n = len(pairs[0][1]), len(pairs[0][0])
    columns = []
    for i in range(m):
        for j in range(n):
            # Apply to E_ij by taking the outer product B[:, i] A[:, j]^T.
            totals = {}
            for a, b in pairs:
                for u in range(m):
                    if b[u][i]:
                        for v in range(n):
                            f = b[u][i] * a[v][j]
                            if f:
                                k = u * n + v
                                totals[k] = totals.get(k, 0) + f
            columns.append({k: Fraction(x, len(pairs)) for k, x in totals.items() if x})
    return columns


def accumulate(vector, column, scalar):
    for i, x in column.items():
        value = vector.get(i, 0) + x * scalar
        if value:
            vector[i] = value
        else:
            vector.pop(i, None)


def multiply(columns, vector):
    image = {}
    for j, x in vector.items():
        accumulate(image, columns[j], x)
    return image


def eliminate(columns):
    """Exact Gaussian elimination on columns, returning an image basis."""
    pivots = {}
    for column in columns:
        work = column.copy()
        while work:
            row = min(work)
            if row not in pivots:
                pivots[row] = {i: x / work[row] for i, x in work.items()}
                break
            accumulate(work, pivots[row], -work[row])
    return [pivots[key] for key in sorted(pivots)]


@lru_cache(maxsize=1)
def operators():
    return tuple(map(reynolds, (
        dihedral(3, rotations_only=True), quadruped(), dihedral(6),
        dihedral(6, regular=True), quadruped(signed=True), parity(),
        dihedral(3), quadruped(copies=2), parity(drop_determinant=True),
    )))


def dense(basis):
    if any(x.denominator != 1 or not 0 <= i < 9 for v in basis for i, x in v.items()):
        raise ValueError("unexpected nonintegral or oversized image basis")
    return [[int(vector.get(i, 0)) for i in range(9)] for vector in basis]


def measure():
    maps = operators()
    bases = [eliminate(columns) for columns in maps]
    actual = [len(b) for b in bases[:6]]
    cases = [{"name": name, "predicted": k, "rank": rank}
             for name, k, rank in zip(NAMES, PREDICTED, actual, strict=True)]
    # Row-major coordinates of (x2-x3, x3-x1, x1-x2).
    skew = {1: 1, 2: -1, 3: -1, 5: 1, 6: 1, 7: -1}
    idempotent = all(multiply(cols, c) == c for cols in maps for c in cols)
    # Treating the unique complex pair as a single real scalar changes
    # only C3. D6 has two real degree-two constituents, not such pairs.
    wrong_type = [2, 4, 4, 12, 4, 2]
    controls = {
        "idempotent": idempotent,
        "c3_member": multiply(maps[0], skew) == skew,
        "d3_excluded": multiply(maps[6], skew) != skew and len(bases[6]) == 2,
        "wrong_type": [i for i, (x, y) in enumerate(zip(actual, wrong_type))
                       if x != y] == [0],
        "wrong_parity": len(bases[8]) == 3 and len(bases[5]) == 2,
        "cross_axes": bases[5] == [{1: 1}, {3: 1}],
        "polar_diagonal": bases[8] == [{0: 1}, {4: 1}, {8: 1}],
        "two_copies": len(bases[7]) == 4 * len(bases[1]) == 16,
    }
    valid = tuple(actual) == PREDICTED and all(controls.values())
    return {
        "cases": cases, "controls": controls, "wrong_type_prediction": wrong_type,
        "cyclic_image_basis": dense(bases[0]), "axial_image_basis": dense(bases[5]),
        "wrong_parity_rank": len(bases[8]), "d3_rank": len(bases[6]),
        "two_copy_rank": len(bases[7]), "sixty_four_copy_dimension": len(bases[1]) * 64**2,
        "verdict": "falsifier-rejected" if valid else "falsifier-holds",
    }


class Laws(unittest.TestCase):
    def test_reynolds_is_idempotent_exact(self):
        for cols in operators():
            for col in cols:
                self.assertEqual(multiply(cols, col), col)

    def test_rank_cases(self):
        self.assertEqual([len(eliminate(c)) for c in operators()[:6]], list(PREDICTED))
        self.assertEqual(len(eliminate(operators()[7])), 16)
        self.assertEqual(measure()["sixty_four_copy_dimension"], 16384)
        # Exercise nontrivial pivot subtraction as well as disjoint supports.
        self.assertEqual(len(eliminate([{0: Fraction(2), 1: Fraction(3)},
                                        {0: Fraction(4), 1: Fraction(6)},
                                        {0: Fraction(2), 1: Fraction(2)}])), 2)

    def test_membership_c3_vs_d3(self):
        values = measure()
        self.assertTrue(values["controls"]["c3_member"])
        self.assertTrue(values["controls"]["d3_excluded"])
        a, b, c = values["cyclic_image_basis"]
        self.assertEqual(a, [1, 0, 0, 0, 1, 0, 0, 0, 1])
        self.assertEqual([x - y for x, y in zip(b, c)], [0, 1, -1, -1, 0, 1, 1, -1, 0])

    def test_wrong_rule_disagrees(self):
        self.assertTrue(measure()["controls"]["wrong_type"])

    def test_parity_rule_discriminates(self):
        self.assertEqual(eliminate(operators()[5]), [{1: 1}, {3: 1}])
        self.assertEqual(eliminate(operators()[8]), [{0: 1}, {4: 1}, {8: 1}])
        # Conjugation cancels equal signs on input and output of case 5.
        self.assertEqual(operators()[4], operators()[1])


if __name__ == "__main__":
    record = registration()
    if sys.argv[1:] == ["--check"]:
        print(record["tool"]["pin"])
    elif sys.argv[1:] == ["--test"]:
        unittest.main(argv=[sys.argv[0]], verbosity=2)
    elif len(sys.argv) == 1:
        result = measure()
        result.update(schema="frob.pilot.marrow-blocks/1", pilot=PILOT,
                      protocol=record["protocol"]["blake3"], script=record["tool"]["pin"])
        print(json.dumps(result, sort_keys=True, separators=(",", ":")))
    else:
        raise SystemExit("expected --check, --test, or no argument")

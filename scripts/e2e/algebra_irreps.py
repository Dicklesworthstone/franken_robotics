#!/usr/bin/env python3
"""N13-20. Check the operator's exact wire data against the pinned analytic oracle."""
from hashlib import sha256
import json
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "tests/fixtures/oracle/characters"
GROUPS = [f"{g}{n}{suffix}" for n in range(1, 13) for g in "CD"
          for suffix in ("", "xC2")] + ["S4"]


class Difference(ValueError):
    def __init__(self, field, expected, actual):
        self.field = field
        super().__init__(f"{field} expected {str(expected)[:320]} got {str(actual)[:320]}")


def compact(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)


def same(field, got, expected):
    if type(got) is not type(expected) or compact(got) != compact(expected):
        raise Difference(field, expected, got)


def unique(pairs):
    obj = dict(pairs)
    same("unique members", len(obj), len(pairs))
    return obj


def decode(raw):
    return json.loads(raw, object_pairs_hook=unique)


def reference(family):
    if family not in GROUPS:
        raise ValueError(family)
    path = FIXTURES / f"{family}.json"
    record = decode(path.read_bytes())
    digest = record["bytes_sha256"]
    record["bytes_sha256"] = "0" * 64
    same("reference digest", sha256((compact(record)+"\n").encode()).hexdigest(), digest)
    script = "tools/oracle/characters.py"
    same("reference script", record["script"],
         dict(path=script, sha256=sha256((ROOT / script).read_bytes()).hexdigest()))
    same("reference status", [record["status"], record["oracle"], record["payload"]["family"]],
         ["active", "KA-258/analytic", family])
    return record["payload"]


def scaled(chi, factor):
    """Multiply the oracle's canonical cyclotomic string by a nonnegative integer."""
    if not factor or chi == "0":
        return "0"
    terms = re.findall(r"([+-]?)([^+-]+)", chi)
    result = []
    for sign, term in terms:
        if "z" in term:
            scalar, suffix = term.split("z")
            coefficient = int(scalar.removesuffix("*") or 1) * factor
            term = (f"{coefficient}*" if coefficient != 1 else "") + "z" + suffix
        else:
            term = str(int(term) * factor)
        result.append(sign + term)
    return "".join(result)


def operation(raw):
    p, s = raw["images"], raw["signs"]
    same("generator permutation", sorted(p), list(range(len(p))))
    same("generator signs", [abs(x) for x in s], [1]*len(p))
    return tuple(zip(p, s, strict=True))


def compose(a, b):
    return tuple((a[i][0], sign*a[i][1]) for i, sign in b)


def closure(result):
    """Compute the product table directly on signed permutation pairs."""
    n, products = result["order"], result["products"]
    gens = [operation(g) for g in result["generators"]]
    size = len(gens[0])
    elems = [tuple((i, 1) for i in range(size))]
    lookup = {elems[0]: 0}
    for x in elems:
        for gen in gens:
            y = compose(gen, x)
            if y not in lookup:
                lookup[y] = len(elems)
                elems.append(y)
                if len(elems) > n:
                    raise Difference("generator closure", n, len(elems))
    same("closure order", len(elems), n)
    same("generator indices", result["generator_indices"], [lookup[x] for x in gens])
    same("product table height", len(products), n)
    for i, x in enumerate(elems):
        expected = [lookup[compose(x, y)] for y in elems]
        same(f"products/{i}", products[i], expected)
    inverse = [row.index(0) for row in products]
    cmap = result["class_map"]
    same("class map length", len(cmap), n)
    for x in range(n):
        orbit = {products[products[g][x]][inverse[g]] for g in range(n)}
        same(f"conjugacy/{x}", sorted(orbit), [y for y in range(n) if cmap[y] == cmap[x]])
    return inverse, size


def compare(result, ref):
    for key in ("order", "exponent"):
        same(key, result[key], ref[key])
    inv, dim = closure(result)
    columns, inverses = [], []
    rows, cmap = ref["rows"], result["class_map"]
    count = len(rows)
    same("classes", len(result["class_sizes"]), count)
    same("reference classes", len(ref["classes"]), count)
    for i, cls in enumerate(ref["classes"]):
        same("reference index", cls["index"], i)
        x = 0
        for letter in cls["word"]:
            x = result["products"][result["generator_indices"][letter]][x]
        c = cmap[x]
        columns.append(c)
        inverses.append(cmap[inv[x]])
        same(f"class/{i}/size", [cmap.count(c), result["class_sizes"][c]], [cls["size"]]*2)
    same("class bijection", sorted(columns), list(range(count)))
    table = result["character_table"]
    for field in ("character_table", "degrees", "indicators", "conjugates"):
        same(field + " rows", len(result[field]), count)
    actual = []
    for row in table:
        same("row width", len(row), count)
        actual.append([row[c] for c in columns])
    matches = {}
    for row in rows:
        want = row["values"]
        if want not in actual:
            best = min(actual, key=lambda r: sum(x != y for x, y in zip(r, want, strict=True)))
            j = next(j for j, val in enumerate(want) if val != best[j])
            raise Difference(f"character_table/{row['label']}/class/{j}", want[j], best[j])
        i = actual.index(want)
        matches[i] = row
        same(f"degree/{i}", result["degrees"][i], row["degree"])
        same(f"indicator/{i}", result["indicators"][i], row["indicator"])
        conjugate = [table[i][c] for c in inverses]
        same(f"conjugate/{i}", result["conjugates"][i], actual.index(conjugate))
    same("row bijection", len(matches), count)
    parts = []
    free = bias = 0
    same("in/out", result["input"], result["output"])
    space = result["input"]
    same("natural dimension", space["dimension"], dim)
    for key in ("multiplicities", "projector_ranks", "projector_trace_numerators"):
        same(key + " rows", len(space[key]), count)
    for i, row in sorted(matches.items()):
        m, rank = row["natural"]
        same(f"multiplicity/{i}", space["multiplicities"][i], m)
        same(f"rank/{i}", space["projector_ranks"][i], rank)
        traces = space["projector_trace_numerators"][i]
        same(f"projector_traces/{i}/width", len(traces), count)
        for j, c in enumerate(columns):
            same(f"projector_traces/{i}/{j}", traces[c],
                 scaled(row["values"][j], ref["order"] * m))
        opposite = result["conjugates"][i]
        free += m*m
        if row["values"] == ["1"] * count:
            bias = m
        if m and opposite >= i:
            pair = row["indicator"] == 0
            same("complex pair", pair, opposite != i)
            parts.append(dict(character=i, conjugate=opposite, degree=row["degree"],
                              type="complex" if pair else "real", multiplicity=m,
                              real_dimension=row["degree"] * (2 if pair else 1)))
    same("constituents", space["constituents"], parts)
    for key, value in dict(free_parameters=free, reynolds_rank=free,
                           unconstrained_parameters=dim*dim,
                           parameter_ratio=f"{free}/{dim*dim}", bias_parameters=bias).items():
        same(key, result[key], value)
    same("coefficient budget", result["cap_bits"], 63)
    bits = result["peak_bits"]
    if type(bits) is not int or not 0 < bits <= result["cap_bits"]:
        raise Difference("peak_bits", "1..=63", bits)
    return count, bits


def isomorphic(a, b, images):
    """Exhibit the isomorphism and compare characters in their common root basis."""
    n = a["order"]
    same("isomorphic orders", n, b["order"])
    same("common exponent", a["exponent"], b["exponent"])
    phi = {0: 0}
    queue = [0]
    for x in queue:
        for gen, image in zip(a["generator_indices"], images, strict=True):
            y = a["products"][gen][x]
            z = b["products"][image][phi[x]]
            if y not in phi:
                phi[y] = z
                queue.append(y)
            same(f"isomorphism/{x}/{y}", phi[y], z)
    same("isomorphism bijective", sorted(phi.values()), list(range(n)))
    def expanded(result, order):
        return sorted([[row[result["class_map"][i]] for i in order]
                       for row in result["character_table"]])
    same("isomorphic character tables", expanded(a, range(n)),
         expanded(b, [phi[x] for x in range(n)]))


GATE = "GATE-MARROW-02"
CONTROLS = {"C3": "projector_traces/", "D5": "character_table/", "S4": "products/"}
KNOWN = {
    "cyclic": ("C3", "permutation:3", 3),
    "regular": ("C2xC2", "regular*64", 16384),
    "dihedral": ("D6", "permutation:6", 4),
    "rotation": ("C6", "permutation:6", 6),
}


def published():
    with (ROOT / "registries/verbs.toml").open("rb") as source:
        record, = (v for v in tomllib.load(source)["verb"] if v["name"] == "algebra.irreps")
    argv = shlex.split(record["examples"][0])
    same("published verb", argv[:3], ["frob", "algebra", "irreps"])
    same("published json", argv.count("--json"), 1)
    if any("\n" in word or not word for word in argv):
        raise ValueError("invalid registry argument")
    return argv[1:]


def envelope(path):
    answer = decode(path.read_bytes())
    same("verb", answer["verb"], "algebra.irreps")
    same("ok", answer["ok"], True)
    evidence = answer["evidence"]
    for key, value in dict(reality="no-claim", tier="static", determinism="D0",
                           claims=[], origin=["synthetic"], **{"class": "Estimated"}).items():
        same("evidence/" + key, evidence[key], value)
    if not re.fullmatch("[a-f0-9]{64}", evidence["model_id"]):
        raise ValueError("invalid model_id")
    return answer


def parity(path, expected):
    response = decode(path.read_bytes())
    same("JSON-RPC", [response["jsonrpc"], response["id"]], ["2.0", 2])
    result = response["result"]
    same("isError", result["isError"], False)
    same("MCP structured", result["structuredContent"], expected)
    text, = result["content"]
    same("MCP text", text["type"], "text")
    same("MCP duplicate", decode(text["text"]), expected)


def trial(directory, small):
    """Inspect real process outputs. Only the expected mathematical difference counts."""
    groups = [g for g in GROUPS if not small or g == "S4" or int(g[1:].split("x")[0]) <= 6]
    same("coverage", len(groups), 25 if small else 49)
    seen = {}
    peak = classes = entries = 0
    for family in groups:
        path = directory / (family + ".json")
        try:
            first = path.read_bytes()
            again = (directory / (family + ".again.json")).read_bytes()
            same("identical bytes", first, again)
            answer = envelope(path)
            result = answer["result"]
            same("family source", result["group_kind"], "family")
            ref = reference(family)
            count, bits = compare(result, ref)
            seen[family] = result
            peak = max(peak, bits)
            classes += count
            entries += count*count
            if family in CONTROLS:
                parity(directory / (family + ".mcp.json"), answer)
                mutation = envelope(directory / (family + ".mutated.json"))["result"]
                try:
                    compare(mutation, ref)
                except Difference as err:
                    if not err.field.startswith(CONTROLS[family]):
                        raise
                else:
                    raise Difference(f"uncaught/{family}", CONTROLS[family], "agreement")
        except (ValueError, TypeError, KeyError, IndexError) as err:
            raise ValueError(f"{path} vs {FIXTURES}/{family}.json: {err}") from err
    if not small:
        same("oracle coverage", (classes, entries), (437, 5325))

    for a, b in [("C6", "C3xC2"), ("D6", "D3xC2"), ("D2", "C2xC2")]:
        target = seen[b]
        gens = target["generator_indices"]
        images = gens if a == "D2" else [target["products"][gens[0]][gens[-1]], *gens[1:-1]]
        isomorphic(seen[a], target, images)
    renumbered = envelope(directory / "relabel.json")["result"]
    same("declared", renumbered["group_kind"], "declared")
    same("changed labels", renumbered["generators"] != seen["S4"]["generators"], True)
    compare(renumbered, reference("S4"))
    isomorphic(seen["S4"], renumbered, renumbered["generator_indices"])

    for name, (_, _, expected) in {**KNOWN, "published": (None, None, 4)}.items():
        result = envelope(directory / (name + ".json"))["result"]
        same("known " + name, [result["free_parameters"], result["reynolds_rank"]], [expected]*2)
        same("known square", result["input"], result["output"])
        kinds = sorted(part["type"] for part in result["input"]["constituents"])
        if name == "published":
            same("real parts", kinds, ["real"]*4)
        if name == "cyclic":
            same("conjugate pair", kinds, ["complex", "real"])

    for name, code in [("quaternion", 214), ("wide", 214), ("oversize", 215), ("malformed", 802)]:
        answer = decode((directory / (name + ".json")).read_bytes())
        same("refused " + name, [answer["ok"], answer["refusal"]["code"]],
             [False, f"FROB-REF-{code}"])
        if name == "malformed":
            continue
        data = decode(answer["refusal"]["observed"])
        if name == "quaternion":
            fixture = ROOT / "tests/fixtures/irreps/q8_regular.json"
            same("quaternion", [data["order"], data["degree"], data["indicator"]], [8, 2, -1])
            same("Q8 generators", data["generators"], decode(fixture.read_bytes())["generators"])
            same("Q8 character", sorted(data["character"]), ["-2", "0", "0", "0", "2"])
        elif name == "wide":
            same("order limit", data["order"], 257)
            same("generators at limit", data["generators"], [
                dict(images=[1, 0, 2, 3, 4, 5], signs=[1]*6),
                dict(images=[1, 2, 3, 4, 5, 0], signs=[1]*6)])
        else:
            same("size expression", isinstance(data["expression"], str) and bool(data["expression"]), True)
            same("coefficient bound", [data["ranges"]["order"], data["ranges"]["out"]["channels"],
                                       data["budget_bits"], data["cap_bits"]], [4, "1028", 11, 10])
    return dict(presentations=len(groups), classes=classes, entries=entries, peak_bits=peak,
                disagreements=0, metamorphisms=4, controls=len(CONTROLS), parity=3,
                known_answers=len(KNOWN)+1, refusals=4, repeated=len(groups))


def read_receipt(path, seed):
    """Never synthesize a verdict. Rehash the exact bytes written by G1."""
    digest = subprocess.check_output(["b3sum", "--no-names", path], text=True).strip()
    same("content-addressed G1 receipt", path.name, digest + ".json")
    receipt = decode(path.read_bytes())
    for key, expected in dict(schema="frob.gauntlet.receipt/1", tier="G1", seed=seed).items():
        same("receipt/" + key, receipt[key], expected)
    for key in ("commit", "fingerprint", "session", "build_identity", "stack_receipt"):
        if not receipt[key]:
            raise ValueError("missing receipt " + key)
    entry, = (e for e in receipt["entries"] if e["id"] == "ka:KA-258@host")
    same("full host run", [entry["site"], entry["outcome"], "reduced" in entry,
                           entry["measured"]["name"]], ["host", "pass", False, "character_tables"])
    values = entry["measured"]["value"]
    match = re.fullmatch(r"presentations=49 disagreements=0 peak_bits=(\d+) wall_us=(\d+)", values)
    if not match or not 1 <= int(match[1]) <= 63 or int(match[2]) <= 0:
        raise Difference("G1 measurements", "49 exact tables within budget", values)
    with (ROOT / "registries/gates.toml").open("rb") as source:
        gate, = (g for g in tomllib.load(source)["gate"] if g["id"] == GATE)
    required = gate["controls"]
    if len(set(required)) < 3 or len(set(required)) != len(required):
        raise ValueError(f"incomplete {GATE} control registration")
    same("same-run controls", sorted((r["id"], r["outcome"]) for r in receipt["controls"]
                                      if r["gate"] == GATE),
         sorted((control, "caught") for control in required))
    verdict, = (g for g in receipt["gates"] if g["id"] == GATE)
    same("gate eligibility", verdict, dict(id=GATE, line="pass"))
    return dict(receipt=digest, measured=values, gate=GATE, commit=receipt["commit"],
                seed=seed, fingerprint=receipt["fingerprint"], path=str(path))


def main(command, *args):
    if command == "example":
        print(*published(), sep="\n")
    elif command == "references":
        # Check every pinned analytic input even for a reduced smoke run.
        same("rows", sum(len(reference(g)["rows"]) for g in GROUPS), 437)
        same("orders", sum(reference(g)["order"] for g in GROUPS), 726)
        print(*GROUPS, sep="\n")
    elif command == "compare":
        print(compact(trial(Path(args[0]), args[1] == "1")))
    elif command == "receipt":
        print(compact(read_receipt(Path(args[0]), int(args[1]))))
    else:
        raise ValueError(command)


if __name__ == "__main__":
    try:
        main(*sys.argv[1:])
    except (ValueError, KeyError, IndexError, TypeError, OSError) as error:
        sys.exit(str(error))

"""PILOT-HAB-01, v1. Run with Python 3.11+ from the repository root."""

import argparse
import json
import subprocess
import sys
import tomllib
from decimal import Context, localcontext
from decimal import Decimal as D
from hmac import compare_digest
from pathlib import Path

PILOT = "PILOT-HAB-01"
ROOT = Path(__file__).resolve().parents[3]
REGISTER = "crates/frob-conformance/registry/pilots.toml"
PROTOCOL = "docs/pilots/hab-slosh-band.md"
ASSET = "web/static/kitchen/meal/NSF-HOTEL-PAN-HALF-4IN.glb"
CONTEXT = Context(prec=50)
PI = D("3.1415926535897932384626433832795028841971693993751")
G = D("9.81")
BAND = (D(1), D("2.5"))
# Inclusive (L, h) ranges in mm for the independent controls.
PLANTS = {
    "short-deep": ((50, 100), (50, 100)),
    "long": ((800, 1200), (10, 300)),
    "worked": ((290, 310), (90, 110)),
}


def mode(length, depth, n=1):
    """Return angular frequency and cycles/s from positive SI dimensions."""
    if length <= 0 or depth <= 0 or n not in (1, 2, 3):
        raise ValueError("Need positive dimensions and a mode in 1..3")
    with localcontext(CONTEXT):
        k = (2 * n - 1) * PI / length
        exp = (-2 * k * depth).exp()
        omega = (G * k * (1 - exp) / (1 + exp)).sqrt()
        return omega, omega / (2 * PI)


def deep_limit(length):
    with localcontext(CONTEXT):
        return (G * PI / length).sqrt() / (2 * PI)


def display(value):
    return format(value, ".12f")


def measure(box="registered"):
    rows, first, intervals = [], [], []
    if box == "registered":
        lengths = (229, 289)
        levels = range(30, 81)
        geometry = {
            "height_mm": 93,
            "fill_pct": [30, 80],
            "source": "assumed from meal GLB and §19.8",
        }
        axis = "fill_pct"
    else:
        (lo, hi), (bottom, top) = PLANTS[box]
        lengths = range(lo, hi + 1, 10)
        levels = range(bottom, top + 1, 10)
        geometry = {"depth_mm": [bottom, top], "source": "control"}
        axis = "depth_mm"
    for length in lengths:
        hits = []
        for level in levels:
            depth = D(93 * level) / 100000 if box == "registered" else D(level) / 1000
            hz = [mode(D(length) / 1000, depth, n)[1] for n in (1, 2, 3)]
            first.append(hz[0])
            inside = BAND[0] <= hz[0] <= BAND[1]
            if inside:
                hits.append(level)
            rows.append(
                {
                    "length_mm": length,
                    axis: level,
                    "hz": list(map(display, hz)),
                    "in_band": inside,
                }
            )
        if hits:
            intervals.append({"length_mm": length, axis: [hits[0], hits[-1]]})
    count = sum(row["in_band"] for row in rows)
    return {
        "pilot": PILOT,
        "box": box,
        "geometry": geometry,
        "lengths_mm": list(lengths),
        "assumed_band_hz": list(map(display, BAND)),
        "g_m_s2": display(G),
        "grid": rows,
        "in_band_intervals": intervals,
        "count_in_band": count,
        "samples": len(rows),
        "share_in_band": display(D(count) / len(rows)),
        "f1_min_hz": display(min(first)),
        "f1_max_hz": display(max(first)),
        "worked_point_hz": format(mode(D(".30"), D(".10"))[1], ".4f"),
        "verdict": "falsifier-rejected" if count else "falsifier-holds",
    }


def canonical(result):
    text = json.dumps(result, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return (text + "\n").encode()


def git(*args, root=ROOT):
    return subprocess.check_output(["git", *args], cwd=root, timeout=30)


def is_git_checkout_root(root=ROOT):
    base = Path(root).resolve()
    try:
        top = subprocess.check_output(
            ["git", "rev-parse", "--show-toplevel"],
            cwd=base,
            stderr=subprocess.DEVNULL,
            timeout=10,
        )
    except (OSError, subprocess.SubprocessError):
        return False
    text = top.decode().strip()
    if not text:
        return False
    return Path(text).resolve() == base


def digest(data):
    hexcode = subprocess.check_output(["b3sum", "--no-names"], input=data, timeout=10)
    return "blake3:" + hexcode.decode().strip()


def record(raw):
    register = tomllib.loads(raw.decode())
    if register["schema"] != "frob.gauntlet.pilot/1":
        raise ValueError("Unexpected pilot schema")
    (pilot,) = [p for p in register["pilot"] if p["id"] == PILOT]
    return pilot


def introduction(path, root=ROOT):
    output = git("log", "-1", "--diff-filter=A", "--format=%H", "--", path, root=root)
    rev = output.decode().strip()
    if not rev:
        raise ValueError(f"No committed introduction of {path}")
    return rev


def compare_receipt(expected, output):
    try:
        observed = json.loads(output)
        left, right = json.loads(expected)["grid"], observed["grid"]
    except (ValueError, KeyError, TypeError) as exc:
        raise ValueError(f"Malformed slosh receipt: {exc}") from exc
    if output != expected:
        for i, (a, b) in enumerate(zip(left, right)):
            if a != b:
                raise ValueError(
                    f"First differing grid point {i}: expected {a}, observed {b}"
                )
        raise ValueError(
            f"Receipt bytes differ, grid lengths {len(left)} and {len(right)}"
        )
    return observed


def verify(output, root=ROOT):
    """Verify the historical freeze, committed receipt and current replay."""
    base = Path(root)
    p = record((base / REGISTER).read_bytes())
    (result,) = p["result"]
    path = "receipts/pilots/" + result["receipt"].removeprefix("blake3:") + ".json"
    protocol = (base / PROTOCOL).read_bytes()
    if not (
        compare_digest(p["protocol"]["blake3"], digest(protocol))
        and compare_digest(result["protocol_blake3"], p["protocol"]["blake3"])
        and p["protocol"]["frozen"] <= result["date"]
        and int(p["protocol"]["ledger_seq"]) < int(result["ledger_seq"])
        and p["gated_beads"] == ["N19b-13", "N19b-14"]
    ):
        raise ValueError("Protocol, scope or ledger order differs")
    # The Markdown contains a backtick-delimited hex string. Only the TOML
    # register uses the algorithm-prefixed form.
    asset_hex = digest((base / ASSET).read_bytes()).removeprefix("blake3:")
    if f"`{asset_hex}`".encode() not in protocol:
        raise ValueError("Pan geometry differs from the registered mesh")
    expected = (base / path).read_bytes()
    if not compare_digest(digest(expected), result["receipt"]):
        raise ValueError("Receipt does not match committed bytes and BLAKE3")
    observed = compare_receipt(expected, output)
    for value in result["values"]:
        if str(observed[value["name"]]) != value["observed"]:
            raise ValueError(f"Register value differs for {value['name']}")
    if not p["status"] == result["verdict"] == observed["verdict"]:
        raise ValueError("Decision differs from register")

    if is_git_checkout_root(base):
        frozen = introduction(PROTOCOL, root=base)
        scored = introduction(path, root=base)
        previous = record(git("show", f"{frozen}:{REGISTER}", root=base))
        if (
            frozen == scored
            or previous.get("result")
            or previous["status"] != "registered"
        ):
            raise ValueError("Registration must precede scoring")
        git("merge-base", "--is-ancestor", frozen, scored, root=base)
        registration = {k: v for k, v in p.items() if k != "result"}
        if previous != {**registration, "status": "registered"}:
            raise ValueError("Registration changed after freeze")
        if (
            p != record(git("show", f"{scored}:{REGISTER}", root=base))
            or record(git("show", f"{scored}^:{REGISTER}", root=base)) != previous
        ):
            raise ValueError("Result and receipt must arrive together")
        if protocol != git("show", f"{frozen}:{PROTOCOL}", root=base):
            raise ValueError("Protocol, scope or ledger order differs")
        if expected != git("show", f"{scored}:{path}", root=base):
            raise ValueError("Receipt does not match committed bytes and BLAKE3")
        return {
            "commit_order_source": "git_ancestry",
            "frozen": frozen,
            "scored": scored,
            "receipt": result["receipt"],
            "verdict": result["verdict"],
        }

    return {
        "commit_order_source": "ledger_seq_only_no_git",
        "protocol_ledger_seq": p["protocol"]["ledger_seq"],
        "result_ledger_seq": result["ledger_seq"],
        "receipt": result["receipt"],
        "verdict": result["verdict"],
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--plant", choices=PLANTS)
    group.add_argument("--verify", action="store_true")
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args()
    with localcontext(CONTEXT):
        data = canonical(measure(args.plant or "registered"))
        sys.stdout.buffer.write(
            canonical(verify(data, root=args.root)) if args.verify else data
        )

"""Turn the reproduced measurements into N38a-10 append-result inputs.

Each receipt retains its complete table and source identity. Only the pilot
register derives a verdict. All ratios sent for comparison are decimal
strings so the ledger compares the precise counts or printed digits.
"""
import argparse
import datetime
import importlib.metadata
import itertools
import json
import os
import platform
import re
import subprocess
import tomllib
from hmac import compare_digest
from pathlib import Path

from archive_pilots import REVISIONS, cadence_values, compare_cadence, withdrawn_print

ROOT = Path(__file__).resolve().parents[3]
DRAFT = "crates/frob-conformance/src/tenfold/draft_rule.rs"
REGISTER = "crates/frob-conformance/registry/pilots.toml"
K = (5, 10, 20)
SIGMA = (.25, .5, 1.)
RATIOS = (5., 7., 8.5, 10., 12., 15., 20.)
CAMPAIGNS = 100_000


def digest(path):
    return "blake3:" + subprocess.check_output(["b3sum", "--no-names", str(path)], text=True, timeout=60).strip()


def revision():
    # A history-free RCH snapshot must supply the full revision it was made from.
    if (ROOT / ".git").exists() or os.environ.get("GIT_DIR"):
        return subprocess.check_output(["git", "-C", str(ROOT), "rev-parse", "HEAD"], text=True, timeout=60).strip()
    rev = os.environ.get("FROB_GIT_REV", "")
    if not re.fullmatch(r"[0-9a-f]{40}", rev):
        raise ValueError("missing git history and FROB_GIT_REV")
    return rev


def power(stdout, seed):
    rows = {}
    for line in stdout.splitlines():
        if not line.startswith("pt14 "):
            continue
        _, ran_seed, k, sigma, ratio, n, hits, point, confirmed, *rest = line.split()
        key = int(k), float(sigma), float(ratio)
        hits, point, confirmed, *every = map(int, (hits, point, confirmed, *rest))
        if int(ran_seed) != seed or int(n) != CAMPAIGNS or key in rows:
            raise ValueError(f"duplicate cell, wrong seed or campaign count: {line}")
        if (not 0 <= confirmed <= point <= CAMPAIGNS or not 4*point <= hits <= 6*CAMPAIGNS
                or len(every) != 4 or not CAMPAIGNS >= every[0] >= every[1] >= every[2] >= every[3] >= 0):
            raise ValueError(f"inconsistent counts: {line}")
        rows[key] = dict(k=key[0], sigma=key[1], true_ratio=key[2], campaigns=CAMPAIGNS,
                         point_hits=hits, point_only=point, confirmed=confirmed,
                         confirmation_rate=confirmed/CAMPAIGNS, every_brief=every)
    if rows.keys() != set(itertools.product(K, SIGMA, RATIOS)):
        raise ValueError("incomplete power table")
    grid = [rows[key] for key in sorted(rows)]
    at_ten = [r for r in grid if r["true_ratio"] == 10]
    peak = max(at_ten, key=lambda r: r["confirmed"])
    five = sorted((r for r in at_ten if r["k"] == 5), key=lambda r: r["confirmed"])
    reaches = min((r for r in grid if r["confirmed"] >= 80_000), key=lambda r: r["true_ratio"], default=None)
    values = dict(confirmation_rate_upper_bound=f"{peak['confirmation_rate']:.5f}", true_ratio="10",
                  confirmation_rate_five_seeds=f"{five[0]['confirmation_rate']:.5f}..{five[-1]['confirmation_rate']:.5f}",
                  first_ratio_at_80_pct=f"{reaches['true_ratio']:g}" if reaches else "above grid")
    return dict(values=values, grid=grid, peak_at_ten=peak, five_seed_extrema=[five[0], five[-1]],
                first_at_80_pct=reaches, brief_counts=[3, 6, 12, 24], binomial_core=11/64,
                method="re-created, four of six including both held-out briefs, ratio of medians >= 10, "
                       "one-sided 95% lower bound exp(mean log difference - 1.645 * unpooled SE) > 5",
                context="every_brief counts all sample-mean ratios >= 10, separate from the draft rule",
                module=DRAFT, module_digest=digest(ROOT / DRAFT))


def archive_row(row, report, seed, power_log=None):
    rev = report["archive_revision"]
    if report["archive_digest"] != "sha256:" + REVISIONS[rev][1]:
        raise ValueError("wrong archive digest")
    if row == 13:
        if report["confidence"] not in (.975, .95):
            raise ValueError("unrecognized interval level")
        values = report["values"]
        if sum(n for k, n in values.items() if k.startswith("verdict_")) != values["count_pairs_total"]:
            raise ValueError("verdict counts do not add up")
    elif row == 14:
        if power_log is None:
            raise ValueError("missing draft_rule grid")
        report = {**report, **power(power_log.read_text(), seed)}
    elif row == 17:
        if (withdrawn_print(report["wheel"]) or report["control"]["label"] != "undamped control"
                or "undamped control" not in report["wheel"] or report["shaft_damping"] != .002
                or report["control"]["shaft_damping"] != 0.):
            raise ValueError("withdrawn mixed-plant print or missing undamped control label")
        for name, value in (("instantaneous_current_damped", report["instantaneous"]),
                            ("undamped control", report["control"]["magnitude"]),
                            ("spectral_radius_target_current_ff", report["target"]["exact"]),
                            ("spectral_radius_measured_current_ff", report["measured"]["exact"])):
            if report["values"][name] != f"{value:.4f}" or f"{value:.4f}" not in report["wheel"]:
                raise ValueError(f"wheel scalar disagrees with output for {name}")
    elif row == 18:
        differences = compare_cadence(report)
        if report["values"] != cadence_values(report["sweep"]):
            raise ValueError("cadence summary differs from cells")
        report = {**report, "differing_cadence_cells": differences}
    else:
        raise ValueError(f"unexpected archive row {row}")
    return report


def result(row, seed, data, commands, registry, site="host"):
    key = f"PILOT-PT-{row:02}"
    record, = (p for p in tomllib.loads(registry.read_text())["pilot"] if p["id"] == key)
    protocol = record["protocol"]
    proto_path = Path(protocol["path"])
    if not proto_path.is_absolute():
        proto_path = ROOT / proto_path
    if not compare_digest(digest(proto_path), protocol["blake3"]):
        raise ValueError("ledger protocol changed")
    fields = {v["name"] for v in record["expected"]}
    if missing := fields - data["values"].keys():
        raise ValueError(f"{key} missing {sorted(missing)}")
    packages = ["numpy", "scipy"] if row <= 18 else ["numpy", "mpmath"]
    env = [platform.platform(), "Python " + platform.python_version()]
    env.extend(f"{p} {importlib.metadata.version(p)}" for p in packages)
    return dict(date=datetime.datetime.now(datetime.timezone.utc).date().isoformat(),
                bead="N38a-11", seed=str(seed), synthetic=True, site=site,
                hardware_fingerprint=f"{platform.machine()} {platform.processor()} {platform.system()}",
                environment=", ".join(env), protocol_blake3=protocol["blake3"], commands=commands,
                commit=revision(), **data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--row", required=True, type=int, choices=(13, 14, 17, 18, 19, 20))
    parser.add_argument("--seed", required=True, type=int)
    parser.add_argument("--input", required=True, type=Path)
    parser.add_argument("--power-log", type=Path)
    parser.add_argument("--command", dest="commands", action="append", required=True)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--registry", type=Path, default=ROOT / REGISTER)
    args = parser.parse_args()
    try:
        source = json.loads(args.input.read_bytes())
    except (OSError, ValueError) as exc:
        parser.error(f"{args.input}: {exc}")
    site = "host"
    if args.row in (19, 20):
        from contact_conditioning import pilot_observations
        data = pilot_observations(source["surveys"], args.seed, args.row)
        site = "referee" if data["source"].startswith("referee:") else "development-oracle"
    else:
        data = archive_row(args.row, source, args.seed, args.power_log)
    doc = result(args.row, args.seed, data, args.commands, args.registry, site)
    payload = json.dumps(doc, sort_keys=True, separators=(",", ":"), allow_nan=False)
    with args.out.open("x", encoding="utf-8") as stream:
        stream.write(payload)
    print(args.row, digest(args.out), json.dumps(doc["values"]))


if __name__ == "__main__":
    main()

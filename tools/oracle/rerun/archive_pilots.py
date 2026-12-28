"""Replay the two pinned §38.5 archives. Use a private target directory.

The archive contains historical programs. Check the whole ZIP before
extracting it or running any code, even on a repeat invocation.
"""
import argparse
import ast
import contextlib
import csv
import hashlib
import importlib.util
import io
import json
import math
import os
import re
import runpy
import subprocess
import sys
import zipfile
from collections import Counter
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[3]
ARCHIVE = "planning/astra-10x-reproduction.zip"
REVISIONS = {
    "a635b91": (241568, "0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f"),
    "47e8e89": (275178, "9620da42ec82c175209bbcea21ec71d376da31b687f4f2729e36c20476cd7980"),
}
PLANAR = "sill/planar_sill_pilot.py"
# Include the intermediate settings. In the original sweep the smaller
# inertias did not give both designs a perfect score.
CASES = ("registered", "1khz", "rotor_2e-4", "rotor_5e-4", "rotor_1e-3", "rotor_1.5e-3")


def archive_bytes(revision):
    if revision == "a635b91":
        # RCH workers may have the source tree without its Git history.
        if path := os.environ.get("FROB_PILOT_CITED_ZIP"):
            return Path(path).read_bytes()
        return subprocess.check_output(["git", "-C", str(ROOT), "show", revision + ":" + ARCHIVE], timeout=60)
    return (ROOT / ARCHIVE).read_bytes()


def verify_archive(data, revision):
    size, digest = REVISIONS[revision]
    if (len(data), hashlib.sha256(data).hexdigest()) != (size, digest):
        raise ValueError(f"unexpected archive for {revision}")
    return digest


def unpack(data, revision, target):
    digest = verify_archive(data, revision)
    folder = target / "pilots" / digest[:16]
    if folder.is_symlink() or folder.parent.is_symlink():
        raise ValueError("unsafe archive directory")
    folder.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        for item in archive.infolist():
            rel = PurePosixPath(item.filename)
            if rel.is_absolute() or ".." in rel.parts:
                raise ValueError(item.filename)
            if item.is_dir():
                continue
            dest = folder / rel
            if not dest.resolve().is_relative_to(folder.resolve()) or dest.is_symlink():
                raise ValueError(f"unsafe extraction path {rel}")
            body = archive.read(item)
            dest.parent.mkdir(parents=True, exist_ok=True)
            if dest.exists():
                if dest.read_bytes() != body:
                    raise ValueError(f"stale extraction of {rel}")
            else:
                with dest.open("xb") as f:
                    f.write(body)
    return folder


def search(directory):
    """N2 counts rare pairs. Neither decision script simulates campaigns."""
    names = []
    hits = {}
    pattern = re.compile(r"held[_ -]?out|log[_ -]?normal|campaign|median.*10|four.of.six|ten.?fold|confirm.*brief", re.I)
    for path in sorted(directory.rglob("*")):
        if path.suffix not in (".py", ".sh", ".jl", ".ipynb", ".rs"):
            continue
        name = path.relative_to(directory).as_posix()
        names.append(name)
        lines = [line.strip() for line in path.read_text().splitlines() if pattern.search(line)]
        if lines:
            hits[name] = lines
    candidates = {n: n in names for n in ("followups/N2_benchmark.py", "followups/decision_round.py",
                                          "followups/decision_tolerance_audit.py")}
    return dict(programs=len(names), candidates=candidates, matches=hits)


def planar(directory):
    spec = importlib.util.spec_from_file_location("planar_pilot", directory / PLANAR)
    driver = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(driver)
    return driver


def run_grid(driver, *, quick, **kwargs):
    cells = driver.grid(quick=quick)
    numeric = [{k: c[k] for k in ("rf", "rho", "pdx", "mu")} for c in cells]
    result = driver.simulate(numeric, **kwargs)
    keys = [(c["design"], c["edge"], c["pdx"], c["mu"]) for c in cells]
    outcomes = dict(zip(keys, result["outcome"], strict=True))
    if len(outcomes) != (156 if quick else 300):
        raise ValueError("missing or duplicate planar point")
    return outcomes


def recorded_counts(lines):
    """Read all 12 groups, collapsing stage suffixes absent in simulate()."""
    expected = {}
    for line in lines:
        match = re.fullmatch(r"\s*([AB]) (sharp|fillet)\s+pdx=([+-][\d.]+): success\s+(\d+)/25 "
                             r"min-mu-success\s+\S+\s+fails (\{.*\})", line)
        if match is None:
            continue
        design, edge, offset, succeeded, failed = match.groups()
        key = design, edge, float(offset)
        counts = Counter(success=int(succeeded))
        for outcome, n in ast.literal_eval(failed).items():
            counts[outcome.split("@")[0]] += n
        if key in expected or counts.total() != 25:
            raise ValueError(f"invalid archived counts for {key}")
        expected[key] = +counts
    if len(expected) != 12:
        raise ValueError("missing archived cadence counts")
    return expected


def compare_cadence(report):
    """Check the original cells independently of the ledger's broader statement."""
    rev = report["archive_revision"]
    data = archive_bytes(rev)
    verify_archive(data, rev)
    differences = []
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        for case, sample in zip(CASES, report["sweep"], strict=True):
            raw = archive.read(f"sill/sensitivity/pilot_{case}.out").decode()
            header, *lines = raw.splitlines()
            args = dict(item.split("=", 1) for item in header.split())
            if sample["tag"] != args["tag"] or any(
                    sample[k] != float(args[k]) for k in ("dt", "k", "cn", "rotor", "ctrl_hz")):
                raise ValueError(f"wrong settings for {case}")
            expected = recorded_counts(lines)
            totals = Counter()
            for cell in sample["cells"]:
                key = cell["design"], cell["edge"], cell["payload_offset_m"]
                counts = Counter(cell["counts"])
                if key not in expected or counts.total() != 25 or any(
                        type(n) is not int or n <= 0 for n in counts.values()):
                    raise ValueError(f"invalid or duplicate cell for {case} {key}")
                totals[key[0]] += counts["success"]
                original = expected.pop(key)
                if original != counts:
                    differences.append(dict(case=case, cell=key, archived=original, observed=counts))
            if expected:
                raise ValueError(f"missing cells for {case}")
            for design, n in totals.items():
                if sample[design] != dict(successes=n, total=150, fraction=f"{n/150:.3f}"):
                    raise ValueError(f"inconsistent success count for {case} {design}")
    return differences


def cadence_cells(directory, driver, cases):
    for case in cases:
        path = directory / "sill/sensitivity" / f"pilot_{case}.out"
        header, *lines = path.read_text().splitlines()
        args = dict(item.split("=", 1) for item in header.split())
        params = {k: float(args[k]) for k in ("dt", "k", "cn", "rotor", "ctrl_hz")}
        if args["stall_terminal"] != "True" or args["conditions"] != "300":
            raise ValueError(header)
        outcomes = run_grid(driver, quick=False, stall_terminal=True, **params)
        cells = []
        for design in ("A", "B"):
            for edge in ("sharp", "fillet"):
                for pdx in (-0.04, 0., 0.04):
                    counts = Counter(outcome for (d, e, p, _), outcome in outcomes.items()
                                     if (d, e, p) == (design, edge, pdx))
                    assert counts.total() == 25
                    cells.append(dict(design=design, edge=edge, payload_offset_m=pdx, counts=counts))
        def rate(design):
            n = sum(c["counts"]["success"] for c in cells if c["design"] == design)
            return dict(successes=n, total=150, fraction=f"{n/150:.3f}")
        a, b = rate("A"), rate("B")
        reported = re.search(r"P\(success\): A ([\d.]+)\s+B ([\d.]+)", lines[-1])
        if reported is None:
            raise ValueError(f"no recorded fractions for {case}")
        item = dict(tag=args["tag"], **params, A=a, B=b, cells=cells, archived=reported.groups(),
                    matches_archive=reported.groups() == (a["fraction"], b["fraction"]))
        print(json.dumps({k: v for k, v in item.items() if k != "cells"}), file=sys.stderr, flush=True)
        yield item


def cadence_values(sweep):
    # A perfect result requires every 1 kHz and nonzero-inertia cell to pass.
    return dict(success_100hz_zero_inertia_low=sweep[0]["A"]["fraction"],
                success_100hz_zero_inertia_high=sweep[0]["B"]["fraction"],
                success_1khz_or_inertia_low=min(s["A"]["fraction"] for s in sweep[1:]),
                success_1khz_or_inertia_high=min(s["B"]["fraction"] for s in sweep[1:]))


def cadence_summary(driver, sweep):
    nominal, faster, *added = sweep
    assert (nominal["rotor"], nominal["ctrl_hz"]) == (0, 100)
    assert (faster["rotor"], faster["ctrl_hz"]) == (0, 1000)
    assert [(s["rotor"], s["ctrl_hz"]) for s in added] == [(v, 100) for v in (2e-4, 5e-4, 1e-3, 1.5e-3)]
    multipliers = []
    for r in (0.060, 0.075):
        inertia = 0.5 * (0.2 * (r / 0.060)**2) * r**2
        gain = driver.KP_W * driver.KT / (faster["ctrl_hz"] * inertia)
        multipliers.append(abs(1 - gain))
    return dict(values=cadence_values(sweep),
                sweep=sweep, multipliers_1khz=multipliers,
                comparison="Minimum success per design over the 1 kHz and nonzero-inertia cells",
                limitations="Historical exploratory scorer with a latched dwell timer and no strike guard")


def cadence(directory):
    driver = planar(directory)
    return cadence_summary(driver, list(cadence_cells(directory, driver, CASES)))


def winding(directory):
    driver = planar(directory)
    historical = run_grid(driver, quick=True)
    # The historical voltage before saturation is R*icmd + K*(icmd-i) + back_emf.
    # Set K to K-R to obtain R*i + K*(icmd-i) + back_emf. Keep the electrical
    # resistance, clamp, controller cadence and contact model unchanged.
    assert driver.KP_I == 4 and driver.R_M == 1
    driver.KP_I -= driver.R_M
    measured = run_grid(driver, quick=True)
    changed = {key: (before, measured[key]) for key, before in historical.items()
               if before != measured[key]}
    archive = {}
    with (directory / "sill/winding-law-sensitivity.tsv").open() as f:
        for row in csv.DictReader(f, delimiter="\t"):
            key = (row["design"], row["edge"], float(row["payload_offset_m"]), float(row["friction"]))
            if key in archive:
                raise ValueError(f"duplicate winding row: {key}")
            archive[key] = (row["historical"], row["measured_current"])
    differences = [dict(cell=k, rerun=changed.get(k), archive=archive.get(k))
                   for k in sorted(changed.keys() | archive.keys()) if changed.get(k) != archive.get(k)]
    counts = {d: [sum(outcome == "success" for (design, *_), outcome in grid.items() if design == d)
                  for grid in (historical, measured)] for d in ("A", "B")}
    return len(historical), len(changed), counts, differences


def fixed(directory, *, wrong_level=False):
    with contextlib.redirect_stdout(io.StringIO()) as transcript:
        driver = runpy.run_path(str(directory / "sill/promotion_rule.py"))
    n, cp = driver["N"], driver["cp"]
    assert n == 64 and driver["ALPHA"] == .025

    def verdict(a, b, size=n):
        if not wrong_level:
            return driver["verdict"](a, b, size)
        # Only change the Clopper-Pearson level. Keep the decision margin.
        la, ha = cp(a, size, alpha=.05)
        lb, hb = cp(b, size, alpha=.05)
        lo, hi = lb - ha, hb - la
        if lo > .05:
            label = "promote_B"
        elif hi < -.05:
            label = "B_inferior"
        elif lo >= -.05 and hi <= .05:
            label = "practical_tie"
        else:
            label = "inconclusive"
        return label, lo, hi

    counts = Counter(verdict(a, b)[0] for a in range(n+1) for b in range(n+1-a))
    thresholds = [next(b for b in range(n+1-a) if verdict(a, b)[0] == "promote_B") for a in range(4)]
    tie = next(size for size in range(1, 5000) if verdict(0, 0, size)[0] == "practical_tie")
    concordant, first = verdict(0, 0), verdict(0, thresholds[0])
    alpha = .05 if wrong_level else driver["ALPHA"]
    assert math.isclose(concordant[2], 1-(alpha/2)**(1/n), abs_tol=1e-14)
    if not wrong_level:
        assert tie == driver["n_tie"] and thresholds[0] == driver["bmin"]
    return dict(values=dict(sample_size_n=n, count_pairs_total=counts.total(),
                            verdict_promote=counts["promote_B"], verdict_inferior=counts["B_inferior"],
                            verdict_tie=counts["practical_tie"], verdict_inconclusive=counts["inconclusive"],
                            tie_first_reachable_n=tie),
                confidence=1-alpha, thresholds=thresholds,
                concordant=[f"{x:+.4f}" for x in concordant[1:]],
                promoted=[f"{x:+.4f}" for x in first[1:]], driver_975=transcript.getvalue().splitlines())


def withdrawn_print(text):
    # NEG-10/E7-7 concerns the order of the printed values, irrespective of labels.
    return bool(re.search(r"wheel|spectral|radius|instantaneous", text)
                and re.search(r"0\.9207[^0-9]{1,160}2\.7075", text))


def wheel(directory):
    # Capture the historical mixed-plant header. Replay its assertions,
    # then give the undamped scalar its own label in all emitted results.
    with contextlib.redirect_stdout(io.StringIO()) as transcript:
        w = runpy.run_path(str(directory / "followups/wheel_sample.py"), run_name="__main__")
    J, T, b = (w[key] for key in ("INERTIA", "PERIOD", "DAMPING"))
    gain = w["GAIN"] * w["TORQUE_CONSTANT"]
    assert math.isclose(J, .00107890625) and b == .002 and T == .01 and gain == .4
    a = math.exp(-b*T/J)
    damped = abs(a - gain/b * (1-a))
    control = abs(1 - gain*T/J)
    assert f"scalar magnitude {control:.4f}" in transcript.getvalue()

    def radii(tau):
        def step(h):
            return float(w["radius"](w["simulated_map"](tau, h)))
        return dict(exact=float(w["radius"](w["exact_map"](tau))),
                    step_50us=step(50e-6), step_6_25us=step(6.25e-6), step_500us=step(.0005))

    target, measured = radii(.002), radii(.0025)
    first, second = (f"{r['exact']:.4f}" for r in (target, measured))
    line = (f"wheel shaft damping={b} N m s/rad, spectral radii {first}, {second}, "
            f"instantaneous {damped:.4f}, undamped control {control:.4f}")
    assert not withdrawn_print(line)
    assert withdrawn_print(f"wheel spectral radii {first}, {second}, {control:.4f}")  # stale-as-control: E7-7
    assert measured["step_500us"] > 1 > measured["exact"]
    total, changed, successes, differences = winding(directory)
    return dict(values=dict(spectral_radius_target_current_ff=first, spectral_radius_measured_current_ff=second,
                            instantaneous_current_damped=f"{damped:.4f}", labels_changed=changed,
                            labels_total=total, **{"undamped control": f"{control:.4f}"}),
                wheel=line, shaft_damping=b, spin_inertia=J, instantaneous=damped,
                control=dict(label="undamped control", shaft_damping=0., magnitude=control),
                target=target, measured=measured, successes=successes, differing_winding_rows=differences)


DRIVERS = {"fixed": fixed, "wheel": wheel, "search": search, "cadence": cadence,
           "wrong-level": lambda directory: fixed(directory, wrong_level=True)}


def main():
    if not __debug__:
        raise SystemExit("the pilot drivers require assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("driver", choices=DRIVERS)
    parser.add_argument("--target", required=True, type=Path)
    parser.add_argument("--revision", choices=REVISIONS, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    data = archive_bytes(args.revision)
    folder = unpack(data, args.revision, args.target)
    report = DRIVERS[args.driver](folder)
    report.update(archive_revision=args.revision, archive_digest="sha256:" + REVISIONS[args.revision][1])
    payload = json.dumps(report, sort_keys=True, allow_nan=False)
    with args.out.open("x", encoding="utf-8") as stream:
        stream.write(payload)
    print(args.revision, report["archive_digest"], args.driver, report.get("values", {}))


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""BD-043: re-run the Augur plan-time pilots from the reproduction archive.

Runs every driver of the nine groups (ten ledger rows) of BD-043's table on two
extracted revisions of `planning/astra-10x-reproduction.zip` (the cited revision
`a635b91` and the working-tree revision), and writes, per revision, the observed
values of each ledger record as JSON. It never writes the pilot register: the
e2e script turns these values into result documents and appends them through
`pilots append-result`, which derives `reproduced` or `differs`.

Usage:
  python3 -B tools/pilots/augur_rerun.py run --cited-root DIR --wt-root DIR --out DIR [--skip-suite]
  python3 -B tools/pilots/augur_rerun.py results --observed DIR/<label>/observed.json \
      --registry crates/frob-conformance/registry/pilots.toml --revision REV --digest SHA256 \
      [--cited] --commit SHA --date YYYY-MM-DD --fingerprint TEXT --load TEXT --out DIR
  python3 -B tools/pilots/augur_rerun.py compare --observed FILE --registry FILE
  python3 -B tools/pilots/augur_rerun.py digest-check ARCHIVE SHA256
  python3 -B tools/pilots/augur_rerun.py append-check --pilots BIN --registry FILE --root DIR \
      --record ID --result FILE --field NAME

The two checks exit 0 when no defect is seen, 3 when the defect is caught (with a
`caught:` line), and 2 on a harness error (unreadable archive, missing or failing
appender, unexpected output), which a control must never count as caught.

Output, per revision label (`a635b91`, `wt`):
  <out>/<label>/observed.json   records, suite exit codes, runs, bundle receipt digests
  <out>/<label>/sill_pairs.json the 156 (static verdict, dynamic outcome) pairs
  <out>/<label>/stdout/*.txt    every driver's stdout, verbatim

Every value is read from a driver's own output. Two values are derived here and
say so in `derivations`: the bus row's additive peak rule (the driver enumerates
schedules but prints no additive verdict) and the sill pairs' static verdict
(computed with the archive's own `quasistatic_sill` functions, as `verify.py
--all` does). The archive is data: its modules are imported only from the
extraction directory given on the command line.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import platform
import re
import subprocess
import sys
import time
from pathlib import Path

# The admission fixtures' six named counterexamples (BD-043 table, row
# "Admission fixtures") and the output markers that show each one printed:
# a top-level key of r2_contracts.py's JSON, or a line of r4_contracts.py.
NAMED_COUNTEREXAMPLES = [
    ("mass support", [("r2", "inertia_support")]),
    ("design-dependent load", [("r2", "design_load")]),
    ("factory and handoff information", [("r2", "calibration_alias"), ("r2", "handoff")]),
    ("symmetric actions", [("r2", "equivariant_actions")]),
    ("persistent hidden dynamics", [("r2", "gain_persistence")]),
    ("dependent stage outcomes", [("r4", "same 95% stage marginals permit 90% or 95% whole-mission success")]),
]

# Archived receipts each record's `bundle_receipt` digest names.
BUNDLE_RECEIPTS = {
    "PILOT-PT-03": "mor/repro/P02-identification-results.json",
    "PILOT-PT-04": "mor/repro/P02-identification-family.json",
    "PILOT-PT-05": "mor/repro/P03-results.txt",
    "PILOT-PT-08": "pusher/PILOT_RUN.json",
    "PILOT-PT-09": "pusher/audit_pilot/timing_ceiling.out",
    "PILOT-PT-10": "information/deadline_check.txt",
    "PILOT-PT-11": "information/reuse_check.txt",
    "PILOT-PT-12": "information/contract_bus.out",
    "PILOT-PT-16": "sill/pilot_quick.json",
    "PILOT-PT-S3": "followups/r2_contracts.py",
}


class Runner:
    """Runs drivers under one extraction root and keeps a log of every command."""

    def __init__(self, root: Path, out: Path) -> None:
        self.root = root
        self.stdout_dir = out / "stdout"
        self.stdout_dir.mkdir(parents=True, exist_ok=True)
        self.runs: list[dict] = []

    def run(self, name: str, rel_cwd: str, argv: list[str], *, check: bool = True) -> str:
        cwd = self.root / rel_cwd
        t0 = time.perf_counter()
        proc = subprocess.run(argv, cwd=cwd, capture_output=True, text=True)
        wall = time.perf_counter() - t0
        out_path = self.stdout_dir / f"{name}.txt"
        out_path.write_text(proc.stdout, encoding="utf-8")
        shown = " ".join("python3" if a == sys.executable else a for a in argv)
        self.runs.append({
            "name": name,
            "cwd": rel_cwd,
            "command": shown,
            "exit_code": proc.returncode,
            "wall_s": round(wall, 3),
            "stdout_sha256": hashlib.sha256(proc.stdout.encode()).hexdigest(),
        })
        if check and proc.returncode != 0:
            raise SystemExit(
                f"driver `{name}` exited {proc.returncode} in {cwd}:\n{proc.stderr[-2000:]}"
            )
        return proc.stdout


def py(*args: str) -> list[str]:
    return [sys.executable, "-B", *args]


def one(pattern: str, text: str, what: str) -> re.Match:
    m = re.search(pattern, text, re.MULTILINE)
    if m is None:
        raise SystemExit(f"could not find {what} (pattern {pattern!r}) in driver output")
    return m


def suite(r: Runner) -> dict:
    verify = r.run("verify", ".", py("verify.py"), check=False)
    verify_all = r.run("verify_all", ".", py("verify.py", "--all"), check=False)
    negative = r.run("verify_negative", ".", py("verify_negative.py"), check=False)
    codes = {run["name"]: run["exit_code"] for run in r.runs}
    del verify, verify_all
    return {
        "verify_exit": codes["verify"],
        "verify_all_exit": codes["verify_all"],
        "verify_negative_exit": codes["verify_negative"],
        "verify_negative_rejected_lines": sum(
            1 for line in negative.splitlines() if line.startswith("Rejected")
        ),
    }


def material_probe(r: Runner) -> dict:
    doc = json.loads(r.run("P02-identification", "mor/repro", py("P02-identification.py")))
    res = doc["results"]

    def counts(arm: str, law: str) -> dict:
        return res[arm]["per_law"][law]["counts"]

    in_class = sum(counts("sealed_three", law)["correct"] for law in "VPC")
    in_total = sum(sum(counts("sealed_three", law).values()) for law in "VPC")
    expert_equal = all(
        counts("hand_expert_three", law) == counts("sealed_three", law) for law in "VPCD"
    )
    return {
        "in_class_correct": str(in_class),
        "in_class_total": str(in_total),
        "withheld_law_correct": str(counts("sealed_three", "D")["correct"]),
        "withheld_law_total": str(sum(counts("sealed_three", "D").values())),
        "direct_dwell_correct": str(sum(counts("direct", law)["correct"] for law in "VPCD")),
        "total_cases": str(sum(sum(counts("direct", law).values()) for law in "VPCD")),
        "programmed_expert_equals_generator": str(expert_equal).lower(),
    }


def pad_family(r: Runner, audit: str) -> dict:
    doc = json.loads(r.run("P02-identification-family", "mor/repro", py("P02-identification-family.py")))
    source = (r.root / "mor/repro/P02-identification-family.py").read_text(encoding="utf-8")
    target = int(one(r'row\["lower_N"\] >= (\d+)', source, "the family driver's target pull").group(1))
    for law in "VP":
        if not doc[law]["best"]["lower_N"] >= target > doc[law]["highest_upper_bound_among_lighter"]["upper_N"]:
            raise SystemExit(f"family output for {law} is not separated by the target {target} N")
    bound = one(r"^three-pad lower for allowed low V reading (\S+)$", audit, "the admitted-reading bound")
    return {
        "target_pull": str(target),
        "min_mass_v": str(doc["V"]["best"]["mass_g"]),
        "min_mass_p": str(doc["P"]["best"]["mass_g"]),
        "admitted_reading_bound": bound.group(1),
    }


def sensor(r: Runner, audit: str) -> dict:
    out = r.run("P03-sensor", "mor/repro", py("P03-sensor.py"))
    reads = {
        n: one(rf"^n={n} independent=(\S+) common=(\S+)$", out, f"the {n}-read line")
        for n in (3, 5, 7)
    }
    commons = {m.group(2) for m in reads.values()}
    if len(commons) != 1:
        raise SystemExit(f"shared-error success differs across read counts: {sorted(commons)}")
    adaptive = one(
        r"^fixed 7 majority; accuracy, expected length under adaptive stopping (\S+) (\S+) (\S+)$",
        audit,
        "the adaptive-stopping line",
    )
    if adaptive.group(1) != reads[7].group(1):
        raise SystemExit("AUD01's 7-read majority disagrees with P03-sensor.py")
    return {
        "bayes_success_3_reads": reads[3].group(1),
        "bayes_success_5_reads": reads[5].group(1),
        "bayes_success_7_reads": reads[7].group(1),
        "shared_error_bit_success": commons.pop(),
        "stop_at_gap_two_success": adaptive.group(2),
        "stop_at_gap_two_expected_reads": adaptive.group(3),
    }


def pusher(r: Runner) -> tuple[dict, dict]:
    for arm in ("specialized", "composed"):
        json.loads(r.run(f"pilot-{arm}", "pusher", py("pilot.py", "--arm", arm)))
    doc = json.loads(r.run("pilot", "pusher", py("pilot.py")))
    smt = json.loads(r.run("check_locked_pusher_z3", "pusher", py("check_locked_pusher_z3.py")))
    locked = doc["locked_matches"]
    if locked["specialized"] != locked["composed"]:
        raise SystemExit(f"pusher arms disagree on locked matches: {locked}")
    # locked_matches() scores two intervals (gain region, shared commands) per fixture.
    total = 2 * len(doc["fixtures"])
    neg = doc["negative_controls"]
    smt_rows = smt["queries"]
    values = {
        "intervals_matched_per_arm": str(locked["specialized"]),
        "intervals_total_per_arm": str(total),
        "bad_certificates_rejected": str(sum(1 for c in neg.values() if c["rejected"])),
        "bad_certificates_total": str(len(neg)),
        "median_time_ratio_warm": f"{doc['warm']['composed_over_specialized']:.6f}",
        "median_time_ratio_cold": f"{doc['cold']['composed_over_specialized']:.6f}",
        "smt_mismatch_queries_unsat": str(sum(1 for c in smt_rows if c.get("result") == "unsat")),
        "smt_mismatch_queries_total": str(len(smt_rows)),
        "smt_over_exclusion_mutant": str(smt.get("widened_exclusion_mutant")),
    }
    recorded = json.loads((r.root / "pusher/PILOT_RUN.json").read_text(encoding="utf-8"))

    def ratios(run: dict, mode: str) -> list[float]:
        return [t["ns_per_batch"]["composed"] / t["ns_per_batch"]["specialized"] for t in run[mode]["trials"]]

    timing = {
        "receipt_warm_trial_ratios": ratios(recorded, "warm"),
        "receipt_cold_trial_ratios": ratios(recorded, "cold"),
        "warm_median_ns": doc["warm"]["median_ns_per_batch"],
        "cold_median_ns": doc["cold"]["median_ns_per_batch"],
        "warm_trial_ratios": ratios(doc, "warm"),
        "cold_trial_ratios": ratios(doc, "cold"),
    }
    return values, timing


def pusher_audit(r: Runner) -> tuple[dict, dict]:
    out = r.run("timing_ceiling", "pusher/audit_pilot", py("timing_ceiling.py"))
    rows = {}
    for arm in ("specialized", "composed"):
        m = one(
            rf"^{arm}\s+solve=\s*(\S+) us\s+parse\+solve\+json=\s*(\S+) us\s+run_batch \(pilot unit\)=\s*(\S+) us$",
            out,
            f"the {arm} timing row",
        )
        rows[arm] = {"solve": m.group(1), "parse_solve_json": m.group(2), "batch": m.group(3)}
    spec_batch = float(rows["specialized"]["batch"])
    spec_solve = float(rows["specialized"]["solve"])
    residual = spec_batch - spec_solve
    qe = r.run("z3_qe_produce", "pusher/audit_pilot", py("z3_qe_produce.py"))
    answers = [line for line in qe.splitlines() if " z3: " in line]
    direct = [line for line in answers if not line.split(" z3: ", 1)[1].startswith("(let")]
    values = {
        "specialized_full_median": rows["specialized"]["batch"],
        "specialized_solve_only_median": rows["specialized"]["solve"],
        "non_solver_residual": f"{residual:.1f}",
        "composed_full_median": rows["composed"]["batch"],
        "qe_direct_queries_answered": str(len(direct)),
        "qe_direct_queries_total": str(len(answers)),
    }
    timing = {"medians_us": rows, "printed_ceiling_line": one(
        r"^warm ceiling if specialized solve cost -> 0\s+= (\S+)x$", out, "the printed warm ceiling"
    ).group(1)}
    return values, timing


def labels_and_deadlines(r: Runner) -> dict:
    out = r.run("deadline_check", "information", py("deadline_check.py"))
    frontier = {
        k: one(rf"^{label}: closed frontier w <= (\S+) mm$", out, label).group(1)
        for k, label in (
            ("frontier_1_early_label", "early, one tag"),
            ("frontier_2_early_labels", "early, two tags"),
            ("frontier_3_early_labels", "early, three tags"),
            ("frontier_late_label", "late-label mutant"),
        )
    }
    smt = r.run("z3_cod3_tags", "information", ["z3", "compare_cod3_tags.smt2"])
    lines = [line.strip() for line in smt.splitlines()]

    def verdict_after(header: str) -> str:
        if header not in lines:
            raise SystemExit(f"z3 output lacks `{header}`")
        v = lines[lines.index(header) + 1]
        if v not in ("sat", "unsat"):
            raise SystemExit(f"z3 verdict after `{header}` is `{v}`")
        return "true" if v == "sat" else "false"

    frontier["one_label_satisfiable"] = verdict_after("one shared tag")
    frontier["two_labels_satisfiable"] = verdict_after("two available tags")
    return frontier


def decision_reuse(r: Runner) -> dict:
    out = r.run("reuse_check", "information", py("reuse_check.py"))
    rows = re.findall(r"^(.+?) \| (True|False) \| \((\d+), (\d+)\) \| \((\d+), (\d+)\)$", out, re.MULTILINE)
    if not rows:
        raise SystemExit("reuse_check.py printed no state rows")
    receipt = [(int(a), int(b)) for _, _, a, b, _, _ in rows]
    dag = [(int(c), int(d)) for _, _, _, _, c, d in rows]
    if receipt == dag:
        outcome = "tie"
    else:
        outcome = "differs: receipt " + repr(receipt) + " dag " + repr(dag)
    return {
        "edit_states": str(len(rows)),
        "pair_evaluations": str(sum(p for p, _ in receipt)),
        "reductions": str(sum(q for _, q in receipt)),
        "comparator_outcome": outcome,
        "omitted_dependency_inherits_stale_promotion": str(
            "Negative control caught: omitted delivery would inherit Promote." in out
        ).lower(),
    }


def shared_bus(r: Runner) -> dict:
    out = r.run("contract_bus_check", "information", py("contract_bus_check.py"))
    counts = {}
    for ticks in (1, 2):
        m = one(rf"^deadline={ticks}; schedules=(\d+); Z3=(sat|unsat);", out, f"deadline {ticks}")
        n = int(m.group(1))
        if (m.group(2) == "sat") != (n > 0):
            raise SystemExit(f"bus deadline {ticks}: enumeration ({n}) and Z3 ({m.group(2)}) disagree")
        counts[ticks] = n
    # Additive peak rule: each finger's peak current over its admissible actions is
    # one unit, the bus carries one unit, so the rule refuses every deadline. It
    # prunes falsely when the driver enumerates a schedule it refuses.
    finger_peak, bus = 1, 1
    additive_refuses = 2 * finger_peak > bus
    return {
        "one_tick_schedules": str(counts[1]),
        "two_tick_schedules": str(counts[2]),
        "additive_peak_rule_falsely_prunes": str(additive_refuses and any(counts.values())).lower(),
    }


def sill(r: Runner, out_dir: Path) -> tuple[dict, list[dict]]:
    grid = out_dir / "planar_quick.json"
    r.run("planar_sill_pilot", "sill", py("planar_sill_pilot.py", "--quick", "--tag", "quick", "--out", str(grid)))
    r.run("quasistatic_sill", "sill", py("quasistatic_sill.py"))
    sys.path.insert(0, str(r.root / "sill"))
    sys.path.insert(0, str(r.root))
    try:
        from check_additions import quick_grid  # archive module, imported from the extraction root
        from quasistatic_sill import TAU_MAX, h1_front, h2_rear  # archive module
        fresh = quick_grid(json.loads(grid.read_text(encoding="utf-8")))
        archived = quick_grid(json.loads((r.root / "sill/pilot_quick.json").read_text(encoding="utf-8")))
    finally:
        sys.path.remove(str(r.root))
        sys.path.remove(str(r.root / "sill"))
        for mod in ("check_additions", "quasistatic_sill"):
            sys.modules.pop(mod, None)
    pairs = []
    for key in sorted(fresh):
        row = fresh[key]
        center = (row["rf"], row["rho"], row["pdx"])
        front, rear = h1_front(*center), h2_rear(*center)
        static_pass = max(front[0], rear[0]) <= row["mu"] and max(front[1], rear[1]) <= TAU_MAX
        pairs.append({
            "design": key[0],
            "edge": key[1],
            "pdx": key[2],
            "mu": key[3],
            "static": "pass" if static_pass else "fail",
            "dynamic": "success" if row["outcome"] == "success" else "fail",
            "outcome": row["outcome"],
        })
    same_labels = all(fresh[k]["outcome"] == archived[k]["outcome"] for k in fresh) and fresh.keys() == archived.keys()
    pass_both = sum(1 for p in pairs if p["static"] == "pass" and p["dynamic"] == "success")
    fail_both = sum(1 for p in pairs if p["static"] == "fail" and p["dynamic"] == "fail")
    rejected_success = sum(1 for p in pairs if p["static"] == "fail" and p["dynamic"] == "success")
    admitted_fail = sum(1 for p in pairs if p["static"] == "pass" and p["dynamic"] == "fail")
    values = {
        "cases_total": str(len(pairs)),
        "cases_agree": str(pass_both + fail_both),
        "cases_pass_both": str(pass_both),
        "cases_fail_both": str(fail_both),
        "static_rejections_succeed_dynamically": str(rejected_success),
        "static_admissions_fail_dynamically": str(admitted_fail),
        "planar_labels_equal_archived": str(same_labels).lower(),
    }
    return values, pairs


def admission(r: Runner) -> tuple[dict, dict]:
    r2 = r.run("r2_contracts", "followups", py("r2_contracts.py"), check=False)
    r4 = r.run("r4_contracts", "followups", py("r4_contracts.py"), check=False)
    exits = [run["exit_code"] for run in r.runs if run["name"] in ("r2_contracts", "r4_contracts")]
    try:
        r2_keys = set(json.loads(r2))
    except json.JSONDecodeError:
        r2_keys = set()
    r4_lines = {line.strip() for line in r4.splitlines()}
    present = [
        name
        for name, markers in NAMED_COUNTEREXAMPLES
        if all((key in r2_keys) if src == "r2" else (key in r4_lines) for src, key in markers)
    ]
    missing = [name for name, _ in NAMED_COUNTEREXAMPLES if name not in present]
    values = {
        "drivers_exit_zero": str(all(code == 0 for code in exits)).lower(),
        "named_counterexample_cases": str(len(present)),
        "counterexamples_printed": "all" if not missing else "missing: " + ", ".join(missing),
    }
    return values, {"r2": r2, "r4": r4}


def run_revision(root: Path, out: Path, skip_suite: bool) -> tuple[dict, dict]:
    out.mkdir(parents=True, exist_ok=True)
    r = Runner(root, out)
    doc: dict = {"root": str(root), "derivations": {
        "PILOT-PT-12:additive_peak_rule_falsely_prunes": "unit finger peaks summed against the unit bus, set against the driver's enumerated schedules",
        "PILOT-PT-16:static": "the archive's quasistatic_sill h1_front/h2_rear against mu and TAU_MAX, as check_additions.planar() does",
        "PILOT-PT-S3:named_counterexample_cases": "markers of NAMED_COUNTEREXAMPLES in r2_contracts.py JSON keys and r4_contracts.py lines",
    }}
    doc["suite"] = None if skip_suite else suite(r)
    audit = r.run("AUD01-recheck", "mor/repro", py("AUD01-recheck.py"))
    records = {
        "PILOT-PT-03": material_probe(r),
        "PILOT-PT-04": pad_family(r, audit),
        "PILOT-PT-05": sensor(r, audit),
    }
    records["PILOT-PT-08"], timing08 = pusher(r)
    records["PILOT-PT-09"], timing09 = pusher_audit(r)
    records["PILOT-PT-10"] = labels_and_deadlines(r)
    records["PILOT-PT-11"] = decision_reuse(r)
    records["PILOT-PT-12"] = shared_bus(r)
    records["PILOT-PT-16"], pairs = sill(r, out)
    records["PILOT-PT-S3"], printed = admission(r)
    doc["records"] = records
    doc["timing"] = {"PILOT-PT-08": timing08, "PILOT-PT-09": timing09}
    doc["bundle_receipts"] = {
        rec: {"path": rel, "sha256": hashlib.sha256((root / rel).read_bytes()).hexdigest()}
        for rec, rel in BUNDLE_RECEIPTS.items()
    }
    doc["runs"] = r.runs
    (out / "sill_pairs.json").write_text(json.dumps(pairs, indent=1) + "\n", encoding="utf-8")
    return doc, printed


# Driver runs behind each record's values (names as logged by Runner.run).
RECORD_RUNS = {
    "PILOT-PT-03": ["P02-identification"],
    "PILOT-PT-04": ["P02-identification-family", "AUD01-recheck"],
    "PILOT-PT-05": ["P03-sensor", "AUD01-recheck"],
    "PILOT-PT-08": ["pilot-specialized", "pilot-composed", "pilot", "check_locked_pusher_z3"],
    "PILOT-PT-09": ["timing_ceiling", "z3_qe_produce"],
    "PILOT-PT-10": ["deadline_check", "z3_cod3_tags"],
    "PILOT-PT-11": ["reuse_check"],
    "PILOT-PT-12": ["contract_bus_check"],
    "PILOT-PT-16": ["planar_sill_pilot", "quasistatic_sill"],
    "PILOT-PT-S3": ["r2_contracts", "r4_contracts"],
}


def write_results(args: argparse.Namespace) -> int:
    """Turn one revision's observed.json into one result document per ledger record."""
    import tomllib

    observed = json.loads(args.observed.read_text(encoding="utf-8"))
    register = tomllib.loads(args.registry.read_text(encoding="utf-8"))
    protocols = {p["id"]: p["protocol"]["blake3"] for p in register["pilot"]}
    env = observed["environment"]
    environment = (
        f"{env['platform']}; CPython {env['python']}; NumPy {env['numpy']}; SciPy {env['scipy']}; "
        f"{env['z3']}; load average {args.load}"
    )
    runs = {run["name"]: run for run in observed["runs"]}
    pairs = json.loads((args.observed.parent / "sill_pairs.json").read_text(encoding="utf-8"))
    args.out.mkdir(parents=True, exist_ok=True)
    fetch = (
        [f"git show {args.revision}:planning/astra-10x-reproduction.zip"]
        if args.cited
        else ["cp planning/astra-10x-reproduction.zip"]
    )
    for record, values in sorted(observed["records"].items()):
        commands = fetch + [
            "python3 -B tools/pilots/augur_rerun.py run --cited-root <a635b91> --wt-root <working tree> --out <scratch>"
        ] + [f"(cd {runs[n]['cwd']} && {runs[n]['command']})" for n in RECORD_RUNS[record]]
        doc = {
            "bead": "BD-043",
            "date": args.date,
            "protocol_blake3": protocols[record],
            "site": "host",
            "environment": environment,
            "commands": commands,
            "commit": args.commit,
            "hardware_fingerprint": args.fingerprint,
            "seed": "",
            "archive_revision": args.revision,
            "archive_digest": args.digest,
            "synthetic": True,
            "values": values,
            "bundle_receipt": {
                "path": observed["bundle_receipts"][record]["path"],
                "sha256": observed["bundle_receipts"][record]["sha256"],
            },
            "driver_stdout_sha256": {n: runs[n]["stdout_sha256"] for n in RECORD_RUNS[record]},
        }
        if record == "PILOT-PT-08":
            doc["timing"] = observed["timing"]["PILOT-PT-08"]
        if record == "PILOT-PT-09":
            doc["timing"] = observed["timing"]["PILOT-PT-09"]
        if record == "PILOT-PT-16":
            doc["sill_pairs"] = pairs
        (args.out / f"{record}.json").write_text(json.dumps(doc, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    print(args.out)
    return 0


def compare(args: argparse.Namespace) -> int:
    """Print one tab-separated line per expected value of every record in observed.json:
    record, name, kind, observed, expected, min, max, shown. `shown` is the observed value
    as the ledger compares it: rounded to the expected value's printed places for
    `printed-digits`, verbatim otherwise. PILOT-PT-09's ceiling, which the ledger recomputes
    and never takes from a run, is recomputed here the same way (composed / residual)."""
    import tomllib
    from decimal import ROUND_HALF_UP, Decimal

    observed = json.loads(args.observed.read_text(encoding="utf-8"))
    register = {p["id"]: p for p in tomllib.loads(args.registry.read_text(encoding="utf-8"))["pilot"]}
    for record, values in sorted(observed["records"].items()):
        values = dict(values)
        if record == "PILOT-PT-09":
            values["zero_cost_solver_ceiling_warm"] = str(
                Decimal(values["composed_full_median"]) / Decimal(values["non_solver_residual"])
            )
        for exp in register[record]["expected"]:
            obs = values.get(exp["name"], "<missing>")
            shown = obs
            if exp["kind"] == "printed-digits" and obs != "<missing>":
                places = len(exp["value"].split(".", 1)[1]) if "." in exp["value"] else 0
                shown = str(Decimal(obs).quantize(Decimal(1).scaleb(-places), rounding=ROUND_HALF_UP))
            # `-` marks an absent bound: bash `read` merges consecutive tab separators.
            row = [record, exp["name"], exp["kind"], obs, exp["value"], exp.get("min") or "-", exp.get("max") or "-", shown]
            print("\t".join(row))
    return 0


# Exit codes of the two control checks. A caught defect has its own code and an exact
# marker line, so that a missing file, a missing executable or a crash (CLEAN never,
# HARNESS always) is never read as a caught defect.
CLEAN, CAUGHT, HARNESS = 0, 3, 2


def digest_check(args: argparse.Namespace) -> int:
    """CAUGHT when the archive's SHA-256 differs from the recorded digest; HARNESS when the
    archive cannot be read."""
    try:
        got = hashlib.sha256(args.archive.read_bytes()).hexdigest()
    except OSError as e:
        print(f"harness error: cannot read {args.archive}: {e}")
        return HARNESS
    if got == args.sha256:
        print("digest matches the recorded pair")
        return CLEAN
    print(f"caught: digest {got} != recorded {args.sha256}")
    return CAUGHT


def append_check(args: argparse.Namespace) -> int:
    """Append one result document to a (scratch) ledger. CAUGHT when the ledger derives
    `differs` naming `--field`; CLEAN when it derives `reproduced`; HARNESS when the
    appender cannot run, fails, or prints anything else."""
    argv = [str(args.pilots), "append-result", args.record, "--result", str(args.result),
            "--registry", str(args.registry), "--root", str(args.root)]
    try:
        out = subprocess.run(argv, capture_output=True, text=True, timeout=600)
    except (OSError, subprocess.SubprocessError) as e:
        print(f"harness error: cannot run {args.pilots}: {e}")
        return HARNESS
    line = out.stdout.strip().splitlines()[-1] if out.stdout.strip() else ""
    if out.returncode != 0:
        print(f"harness error: append-result exited {out.returncode}: {out.stderr.strip()[-400:]}")
        return HARNESS
    if line == "reproduced" or line.startswith("reproduced ("):
        print(f"not caught: {args.record} reads {line}")
        return CLEAN
    if line.startswith("differs (") and line.endswith(")"):
        body = line[len("differs (") : -1]
        if any(part.startswith(f"{args.field} (") for part in body.split("; ")):
            print(f"caught: {args.record} {line}")
            return CAUGHT
    print(f"harness error: unexpected append-result output {line!r}")
    return HARNESS


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="mode", required=True)
    run_p = sub.add_parser("run", help="run every driver on both revisions")
    run_p.add_argument("--cited-root", type=Path, help="extracted cited revision (absent without history)")
    run_p.add_argument("--wt-root", type=Path, required=True)
    run_p.add_argument("--out", type=Path, required=True)
    run_p.add_argument("--skip-suite", action="store_true", help="skip verify.py, verify.py --all, verify_negative.py")
    res_p = sub.add_parser("results", help="write the ledger result documents of one revision")
    res_p.add_argument("--observed", type=Path, required=True)
    res_p.add_argument("--registry", type=Path, required=True)
    res_p.add_argument("--revision", required=True)
    res_p.add_argument("--digest", required=True)
    res_p.add_argument("--cited", action="store_true")
    res_p.add_argument("--commit", required=True)
    res_p.add_argument("--date", required=True)
    res_p.add_argument("--fingerprint", required=True)
    res_p.add_argument("--load", required=True)
    res_p.add_argument("--out", type=Path, required=True)
    cmp_p = sub.add_parser("compare", help="list each expected value with its observed value")
    cmp_p.add_argument("--observed", type=Path, required=True)
    cmp_p.add_argument("--registry", type=Path, required=True)
    dig_p = sub.add_parser("digest-check", help="exit 3 when an archive's SHA-256 differs from the record")
    dig_p.add_argument("archive", type=Path)
    dig_p.add_argument("sha256")
    app_p = sub.add_parser("append-check", help="exit 3 when an appended result reads differs on --field")
    app_p.add_argument("--pilots", type=Path, required=True)
    app_p.add_argument("--registry", type=Path, required=True)
    app_p.add_argument("--root", type=Path, required=True)
    app_p.add_argument("--record", required=True)
    app_p.add_argument("--result", type=Path, required=True)
    app_p.add_argument("--field", required=True)
    args = ap.parse_args()
    if args.mode == "results":
        return write_results(args)
    if args.mode == "compare":
        return compare(args)
    if args.mode == "digest-check":
        return digest_check(args)
    if args.mode == "append-check":
        return append_check(args)
    env = {
        "python": platform.python_version(),
        "platform": f"{platform.system()}-{platform.machine()}",
        "z3": subprocess.run(["z3", "--version"], capture_output=True, text=True).stdout.strip(),
    }
    for mod in ("numpy", "scipy"):
        try:
            env[mod] = __import__(mod).__version__
        except ImportError:
            env[mod] = "absent"
    docs = {}
    printed = {}
    for label, root in (("a635b91", args.cited_root), ("wt", args.wt_root)):
        if root is not None:
            docs[label], printed[label] = run_revision(root.resolve(), args.out / label, args.skip_suite)
    # S3's falsifier compares the working tree's printed output with the cited revision's.
    same = (
        str(printed["a635b91"] == printed["wt"]).lower()
        if len(printed) == 2
        else "not-run: one revision only"
    )
    for label, doc in docs.items():
        doc["records"]["PILOT-PT-S3"]["cited_output_byte_equal"] = same
        doc["environment"] = env
        (args.out / label / "observed.json").write_text(json.dumps(doc, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    print(json.dumps({label: doc["records"] for label, doc in docs.items()}, indent=1, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())

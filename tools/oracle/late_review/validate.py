#!/usr/bin/env python3
"""Validator and summary reporter for N00-32 (66 late-added mechanisms two-pass review).

Validates `docs/provenance/late_review.toml` (`schema = "frob.late_review/1"`),
cross-checks live recomputation counts from `recompute.py` and live gate/registry
coherence counts from `coherence.py`, checks `docs/provenance/review_log.toml`
Rounds 19 and 20, verifies zero open critical findings on ready beads in
`.beads/issues.jsonl`, and emits per-subsystem / per-mechanism summaries.

Pure Python 3 stdlib; determinism class D0.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tomllib
from collections import defaultdict
from pathlib import Path
from typing import Any

if __package__ in (None, ""):
    _repo_root_hint = str(Path(__file__).resolve().parents[3])
    if _repo_root_hint not in sys.path:
        sys.path.insert(0, _repo_root_hint)
    from tools.oracle.late_review.coherence import parse_n00_32_mechanisms, run_coherence_checks
    from tools.oracle.late_review.recompute import run_recomputations
else:
    from .coherence import parse_n00_32_mechanisms, run_coherence_checks
    from .recompute import run_recomputations

EXPECTED_SCHEMA = "frob.late_review/1"
VALID_PASSES = {"math", "coherence"}
VALID_VERDICTS = {"clean", "findings"}
VALID_SEVERITIES = {"critical", "major", "minor"}
VALID_DISPOSITIONS = {"applied", "rejected", "deferred"}
VALID_STATUSES = {"open", "closed"}
ACTIVE_BEAD_STATUSES = {"open", "ready", "in_progress", "rework"}


def _check_no_floats(obj: Any, path: str, errors: list[str]) -> None:
    if isinstance(obj, float):
        errors.append(f"float value disallowed by frob_core::registry::toml at {path}: {obj!r}")
    elif isinstance(obj, dict):
        for k, v in obj.items():
            _check_no_floats(v, f"{path}.{k}", errors)
    elif isinstance(obj, list):
        for idx, item in enumerate(obj):
            _check_no_floats(item, f"{path}[{idx}]", errors)


TERMINAL_BEAD_STATUSES = {"closed", "cancelled", "tombstone"}


def _load_bead_ready_map(repo_root: Path) -> tuple[dict[str, dict[str, Any]], bool]:
    path = repo_root / ".beads/issues.jsonl"
    if not path.is_file():
        return {}, False
    raw: list[dict[str, Any]] = []
    status_by_id: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        s = line.strip()
        if not s:
            continue
        obj = json.loads(s)
        raw.append(obj)
        status_by_id[obj["id"]] = obj.get("status", "")

    out: dict[str, dict[str, Any]] = {}
    for obj in raw:
        status = obj.get("status", "")
        unmet = 0
        for dep in obj.get("dependencies", []):
            if dep.get("type") == "blocks":
                dep_st = status_by_id.get(dep.get("depends_on_id", ""))
                if dep_st not in TERMINAL_BEAD_STATUSES:
                    unmet += 1
        labels = set(obj.get("labels", []))
        is_ready = (
            status in ACTIVE_BEAD_STATUSES
            and unmet == 0
            and "blocked-by-review" not in labels
        )
        rec = {
            "id": obj["id"],
            "status": status,
            "unmet_blockers": unmet,
            "labels": sorted(labels),
            "is_ready": is_ready,
        }
        out[obj["id"]] = rec
        if status in {"cancelled", "tombstone"}:
            continue
        alias_keys: list[str] = []
        if obj.get("external_ref"):
            alias_keys.append(obj["external_ref"])
        m = re.match(r"^\[([A-Za-z0-9_-]+)\]", obj.get("title", ""))
        if m:
            alias_keys.append(m.group(1))
        for k in alias_keys:
            existing = out.get(k)
            if existing is None or (rec["is_ready"] and not existing["is_ready"]) or existing["status"] not in ACTIVE_BEAD_STATUSES:
                out[k] = rec
    return out, True


def validate_late_review(
    repo_root: Path,
    *,
    defs_root: Path | None = None,
    gates_toml: Path | None = None,
    n40_10: Path | None = None,
    late_review_toml: Path | None = None,
    review_log_toml: Path | None = None,
) -> dict[str, Any]:
    """Run full schema, oracle-parity, review-log, and ready-bead validation."""
    errors: list[str] = []
    defs_dir = defs_root or (repo_root / "planning/fable/beads/defs")
    lr_path = late_review_toml or (repo_root / "docs/provenance/late_review.toml")
    rl_path = review_log_toml or (repo_root / "docs/provenance/review_log.toml")

    lr_doc = tomllib.loads(lr_path.read_text(encoding="utf-8"))
    _check_no_floats(lr_doc, "late_review", errors)

    if lr_doc.get("schema") != EXPECTED_SCHEMA:
        errors.append(f"expected schema {EXPECTED_SCHEMA!r}, got {lr_doc.get('schema')!r}")

    math_round = lr_doc.get("math_round")
    coh_round = lr_doc.get("coherence_round")
    if type(math_round) is not int or type(coh_round) is not int or coh_round <= math_round:
        errors.append(f"invalid round numbers math_round={math_round!r}, coherence_round={coh_round!r}")

    canonical = parse_n00_32_mechanisms(defs_dir / "U00/N00-32.md")
    canon_by_name = {m["mechanism"]: m for m in canonical}
    if len(canon_by_name) != 66:
        errors.append(f"expected 66 canonical mechanisms in N00-32.md, got {len(canon_by_name)}")

    # Execute live oracles
    recomp = run_recomputations(defs_dir)
    coher = run_coherence_checks(
        repo_root,
        defs_root_override=defs_dir,
        gates_toml_override=gates_toml,
        n40_10_override=n40_10,
    )
    coh_by_mech: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for chk in coher["checks"]:
        if chk["mechanism"] in canon_by_name:
            coh_by_mech[chk["mechanism"]].append(chk)

    records = lr_doc.get("record", [])
    seen_pairs: set[tuple[str, str]] = set()
    seen_finding_ids: set[str] = set()
    beads_ready, beads_present = _load_bead_ready_map(repo_root)
    if not beads_present:
        errors.append(f"missing .beads/issues.jsonl at {repo_root / '.beads/issues.jsonl'}: cannot verify ready-bead gate")

    sev_counts: dict[str, dict[str, int]] = {
        "math": {"critical": 0, "major": 0, "minor": 0, "open": 0, "open_critical": 0},
        "coherence": {"critical": 0, "major": 0, "minor": 0, "open": 0, "open_critical": 0},
    }
    subsystem_stats: dict[str, dict[str, Any]] = {}
    mechanism_rows: list[dict[str, Any]] = []
    live_mismatches_detail: list[dict[str, Any]] = []

    for idx, rec in enumerate(records):
        mname = rec.get("mechanism", "")
        sub = rec.get("subsystem", "")
        pass_name = rec.get("pass", "")
        round_n = rec.get("round")
        verdict = rec.get("verdict", "")
        vr = rec.get("values_recomputed")
        findings = rec.get("finding", [])

        if pass_name not in VALID_PASSES:
            errors.append(f"record[{idx}]: invalid pass {pass_name!r}")
            continue
        pair = (pass_name, mname)
        if pair in seen_pairs:
            errors.append(f"record[{idx}]: duplicate record for {pair}")
            continue
        seen_pairs.add(pair)

        expected_round = math_round if pass_name == "math" else coh_round
        if type(round_n) is not int or round_n != expected_round:
            errors.append(f"record[{idx}] ({mname}): round {round_n!r} != {expected_round!r}")

        cm = canon_by_name.get(mname)
        if cm is None:
            errors.append(f"record[{idx}]: unknown mechanism {mname!r}")
            continue
        if sub != cm["subsystem"]:
            errors.append(f"record[{idx}] ({mname}): subsystem {sub!r} != {cm['subsystem']!r}")
        if rec.get("beads") != cm["beads"]:
            errors.append(f"record[{idx}] ({mname}): beads mismatch")
        if rec.get("gates") != cm["gates"]:
            errors.append(f"record[{idx}] ({mname}): gates mismatch")
        if not str(rec.get("reviewer_independence", "")).strip():
            errors.append(f"record[{idx}] ({mname}): empty reviewer_independence")

        if (
            not isinstance(vr, dict)
            or type(vr.get("count")) is not int
            or type(vr.get("mismatches")) is not int
        ):
            errors.append(f"record[{idx}] ({mname}): invalid values_recomputed {vr!r}")
            continue
        rec_count = vr["count"]
        rec_mism = vr["mismatches"]
        if rec_count <= 0 or rec_mism < 0 or rec_mism > rec_count:
            errors.append(f"record[{idx}] ({mname}): invalid counts count={rec_count} mismatches={rec_mism}")
        if rec_mism > len(findings):
            errors.append(
                f"record[{idx}] ({mname}, {pass_name}): mismatches ({rec_mism}) > findings ({len(findings)})"
            )
        expected_verdict = "clean" if (len(findings) == 0 and rec_mism == 0) else "findings"
        if verdict != expected_verdict:
            errors.append(
                f"record[{idx}] ({mname}, {pass_name}): verdict {verdict!r} != {expected_verdict!r}"
            )

        # Live oracle parity check (catches wrong-constant, flipped-sign, gate-two-milestones!)
        if pass_name == "math":
            live_m = recomp["by_mechanism"].get(mname)
            if live_m is None:
                errors.append(f"live recompute.py missing mechanism {mname!r}")
            else:
                if live_m["count"] != rec_count or live_m["mismatches"] != rec_mism:
                    errors.append(
                        f"live math oracle drift on `{mname}`: recorded "
                        f"({rec_count}, {rec_mism}) != live ({live_m['count']}, {live_m['mismatches']}) "
                        f"mismatch_ids={live_m['mismatch_ids']}"
                    )
                for chk in live_m["checks"]:
                    if not chk["match"]:
                        live_mismatches_detail.append(
                            {
                                "pass": "math",
                                "mechanism": mname,
                                "subsystem": sub,
                                "check_id": chk["id"],
                                "bead": chk["bead"],
                                "label": chk["label"],
                                "expected": chk["computed"],
                                "observed": chk["printed"],
                            }
                        )
        else:
            c_items = coh_by_mech.get(mname, [])
            live_c_count = len(c_items)
            live_c_mism = sum(1 for x in c_items if not x["pass"])
            if live_c_count != rec_count or live_c_mism != rec_mism:
                bad_details = [
                    f"{x['kind']}({x['subject']}): {x['detail']}"
                    for x in c_items
                    if not x["pass"]
                ]
                errors.append(
                    f"live coherence oracle drift on `{mname}`: recorded "
                    f"({rec_count}, {rec_mism}) != live ({live_c_count}, {live_c_mism}) "
                    f"disagreements={bad_details}"
                )
            for x in c_items:
                if not x["pass"]:
                    live_mismatches_detail.append(
                        {
                            "pass": "coherence",
                            "mechanism": mname,
                            "subsystem": sub,
                            "check_id": x["kind"],
                            "bead": cm["beads"][0],
                            "label": x["subject"],
                            "expected": str(x["expected"]),
                            "observed": str(x["observed"]),
                        }
                    )

        # Findings validation + critical-on-ready-bead enforcement
        f_sevs = {"critical": 0, "major": 0, "minor": 0}
        for f in findings:
            fid = f.get("id", "")
            if not fid or fid in seen_finding_ids:
                errors.append(f"duplicate or empty finding id {fid!r}")
            seen_finding_ids.add(fid)
            sev = f.get("severity", "")
            disp = f.get("disposition", "")
            st = f.get("status", "")
            if sev not in VALID_SEVERITIES:
                errors.append(f"finding {fid}: invalid severity {sev!r}")
                continue
            if disp not in VALID_DISPOSITIONS:
                errors.append(f"finding {fid}: invalid disposition {disp!r}")
            if st not in VALID_STATUSES:
                errors.append(f"finding {fid}: invalid status {st!r}")
            if not str(f.get("disposition_ref", "")).strip():
                errors.append(f"finding {fid}: empty disposition_ref")

            f_sevs[sev] += 1
            sev_counts[pass_name][sev] += 1
            if st == "open":
                sev_counts[pass_name]["open"] += 1
                if sev == "critical":
                    sev_counts[pass_name]["open_critical"] += 1
                    raw_f_bead = f.get("bead", "")
                    f_bead = raw_f_bead.strip() if isinstance(raw_f_bead, str) else ""
                    if not f_bead:
                        errors.append(
                            f"open critical finding {fid}: missing non-empty `bead` reference"
                        )
                    targets = ({f_bead} if f_bead else set()) | set(cm["beads"])
                    for bk in sorted(targets):
                        bst = beads_ready.get(bk)
                        if bst is None:
                            errors.append(
                                f"open critical finding {fid}: target bead `{bk}` not found in .beads/issues.jsonl"
                            )
                        elif bst["is_ready"]:
                            errors.append(
                                f"open critical finding {fid} on ready bead `{bk}` "
                                f"(status={bst['status']}, missing blocked-by-review)"
                            )

        # Aggregate subsystem metrics
        ss = subsystem_stats.setdefault(
            sub,
            {
                "subsystem": sub,
                "mechanisms": set(),
                "math_recomputed": 0,
                "math_mismatches": 0,
                "coherence_checks": 0,
                "coherence_disagreements": 0,
                "critical": 0,
                "major": 0,
                "minor": 0,
                "open": 0,
            },
        )
        ss["mechanisms"].add(mname)
        if pass_name == "math":
            ss["math_recomputed"] += rec_count
            ss["math_mismatches"] += rec_mism
        else:
            ss["coherence_checks"] += rec_count
            ss["coherence_disagreements"] += rec_mism
        ss["critical"] += f_sevs["critical"]
        ss["major"] += f_sevs["major"]
        ss["minor"] += f_sevs["minor"]
        ss["open"] += sum(1 for f in findings if f.get("status") == "open")

        mechanism_rows.append(
            {
                "pass": pass_name,
                "priority_rank": rec.get("priority_rank"),
                "subsystem": sub,
                "mechanism": mname,
                "beads": cm["beads"],
                "gates": cm["gates"],
                "recompute_count": rec_count,
                "mismatches": rec_mism,
                "verdict": verdict,
                "findings_by_severity": f_sevs,
                "open_findings": sum(1 for f in findings if f.get("status") == "open"),
            }
        )

    # Check completeness of 66 x 2
    for pass_name in ("math", "coherence"):
        for cm in canonical:
            if (pass_name, cm["mechanism"]) not in seen_pairs:
                errors.append(f"missing {pass_name} record for `{cm['mechanism']}`")

    # Cross-check review_log.toml Rounds 19 & 20
    if rl_path.is_file():
        rl_doc = tomllib.loads(rl_path.read_text(encoding="utf-8"))
        rounds_by_n = {r["n"]: r for r in rl_doc.get("round", [])}
        for pass_name, rn in (("math", math_round), ("coherence", coh_round)):
            r = rounds_by_n.get(rn)
            if r is None:
                errors.append(f"review_log.toml missing round {rn} for {pass_name} pass")
                continue
            sc = sev_counts[pass_name]
            expected_tally = f"{sc['critical']} critical, {sc['major']} major, {sc['minor']} minor"
            if not re.search(rf"(?<!\d){re.escape(expected_tally)}\b", r.get("findings", "")):
                errors.append(
                    f"review_log.toml round {rn} findings missing exact tally `{expected_tally}`"
                )
            blob = "\n".join(str(r.get(k, "")) for k in ("examined", "by", "findings", "changed"))
            if "N00-32" not in blob or "66" not in blob:
                errors.append(f"review_log.toml round {rn} missing N00-32 / 66 reference")
    else:
        errors.append(f"missing review_log.toml at {rl_path}")

    # Global verb check from coherence.py
    for chk in coher["checks"]:
        if chk["kind"] == "verbs_unique_across_registries" and not chk["pass"]:
            errors.append(f"duplicate verb definitions across VERBS-*: {chk['observed']}")

    subsystems_out = []
    for sub_name in sorted(subsystem_stats):
        st = subsystem_stats[sub_name]
        subsystems_out.append(
            {
                "subsystem": sub_name,
                "mechanisms_reviewed": len(st["mechanisms"]),
                "math_recomputed": st["math_recomputed"],
                "math_mismatches": st["math_mismatches"],
                "coherence_checks": st["coherence_checks"],
                "coherence_disagreements": st["coherence_disagreements"],
                "critical": st["critical"],
                "major": st["major"],
                "minor": st["minor"],
                "open": st["open"],
            }
        )

    return {
        "ok": len(errors) == 0,
        "errors": errors,
        "mechanisms_reviewed": len({r["mechanism"] for r in mechanism_rows}),
        "mechanisms_expected": 66,
        "records_total": len(records),
        "math_round": math_round,
        "coherence_round": coh_round,
        "math_recomputed_total": recomp["total_recomputed"],
        "math_mismatches_total": recomp["total_mismatches"],
        "coherence_checks_total": coher["total_checks"],
        "coherence_disagreements_total": coher["disagreement_count"],
        "severity_counts": sev_counts,
        "critical_open_total": (
            sev_counts["math"]["open_critical"] + sev_counts["coherence"]["open_critical"]
        ),
        "subsystems": subsystems_out,
        "mechanisms": mechanism_rows,
        "mismatches_detail": live_mismatches_detail,
    }


def format_subsystem_table(report: dict[str, Any]) -> str:
    hdr = (
        f"{'Subsystem':<20} {'Mechs':>5} {'Recomp':>6} {'Mism':>5} "
        f"{'CohChk':>6} {'CohDis':>6} {'Crit':>5} {'Maj':>5} {'Min':>5} {'Open':>5}"
    )
    sep = "-" * len(hdr)
    lines = [hdr, sep]
    for s in report["subsystems"]:
        lines.append(
            f"{s['subsystem']:<20} {s['mechanisms_reviewed']:>5} "
            f"{s['math_recomputed']:>6} {s['math_mismatches']:>5} "
            f"{s['coherence_checks']:>6} {s['coherence_disagreements']:>6} "
            f"{s['critical']:>5} {s['major']:>5} {s['minor']:>5} {s['open']:>5}"
        )
    lines.append(sep)
    mc = report["severity_counts"]["math"]
    cc = report["severity_counts"]["coherence"]
    lines.append(
        f"{'TOTAL':<20} {report['mechanisms_reviewed']:>5} "
        f"{report['math_recomputed_total']:>6} {report['math_mismatches_total']:>5} "
        f"{report['coherence_checks_total']:>6} {report['coherence_disagreements_total']:>6} "
        f"{mc['critical'] + cc['critical']:>5} {mc['major'] + cc['major']:>5} "
        f"{mc['minor'] + cc['minor']:>5} {mc['open'] + cc['open']:>5}"
    )
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Validate N00-32 late review records and oracles")
    parser.add_argument("--repo-root", type=Path, default=Path(__file__).resolve().parents[3])
    parser.add_argument("--defs-root", type=Path, default=None)
    parser.add_argument("--gates-toml", type=Path, default=None)
    parser.add_argument("--n40-10", type=Path, default=None)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    report = validate_late_review(
        args.repo_root,
        defs_root=args.defs_root,
        gates_toml=args.gates_toml,
        n40_10=args.n40_10,
    )
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(format_subsystem_table(report))
        print()
        if report["ok"]:
            print(
                f"OK: {report['mechanisms_reviewed']}/{report['mechanisms_expected']} mechanisms reviewed "
                f"(Rounds {report['math_round']} & {report['coherence_round']}); "
                f"open critical findings = {report['critical_open_total']} (0 on ready beads)."
            )
        else:
            print(f"FAILED with {len(report['errors'])} error(s):", file=sys.stderr)
            for err in report["errors"]:
                print(f"  - {err}", file=sys.stderr)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())

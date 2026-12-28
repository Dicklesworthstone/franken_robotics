#!/usr/bin/env python3
"""Validator and per-round summary reporter for N00-30 external review rounds.

Loads `docs/provenance/external_review.toml` (`schema = "frob.external_review/1"`),
recomputes SHA-256 digests of every reviewed material file at the recorded commit,
checks independence statements, dispositions, applied change references, pre-Round-B
planted negative control, and `docs/provenance/review_log.toml` round parity, runs
live recomputation and planted-process-control checks, and prints per-round counts
by severity and by disposition.

Pure Python 3 stdlib; determinism class D0.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from typing import Any

if __package__ in (None, ""):
    _repo_root_hint = str(Path(__file__).resolve().parents[3])
    if _repo_root_hint not in sys.path:
        sys.path.insert(0, _repo_root_hint)
    from tools.oracle.review_rounds.recompute import run_all as run_recompute
else:
    from .recompute import run_all as run_recompute

EXPECTED_SCHEMA = "frob.external_review/1"
REQUIRED_ROUNDS = ("A", "B", "C")
VALID_SEVERITIES = ("critical", "major", "minor")
VALID_DISPOSITIONS = ("applied", "rejected", "deferred")
VALID_STATUSES = ("open", "closed")
SHA256_RE = re.compile(r"\A[0-9a-f]{64}\Z")


def _check_no_floats(obj: Any, path: str, errors: list[str]) -> None:
    if isinstance(obj, float):
        errors.append(f"float value disallowed by frob_core::registry::toml at {path}: {obj!r}")
    elif isinstance(obj, dict):
        for k, v in obj.items():
            _check_no_floats(v, f"{path}.{k}", errors)
    elif isinstance(obj, list):
        for idx, item in enumerate(obj):
            _check_no_floats(item, f"{path}[{idx}]", errors)


def _check_no_forbidden_controls(raw_text: str, errors: list[str]) -> None:
    for idx, ch in enumerate(raw_text):
        code = ord(ch)
        if code < 0x20 and ch not in ("\n", "\r", "\t"):
            errors.append(f"forbidden control char U+{code:04X} at byte offset {idx}")


def _batch_read_files_at_commit(
    repo_root: Path, commit: str, rel_paths: list[str]
) -> dict[str, bytes | None]:
    """Read many git blobs at `commit` in a single `git cat-file --batch` call."""
    out: dict[str, bytes | None] = {}
    unique_paths = list(dict.fromkeys(rel_paths))
    if not unique_paths:
        return out
    if (repo_root / ".git").exists():
        req = "".join(f"{commit}:{p}\n" for p in unique_paths).encode("utf-8")
        proc = subprocess.run(
            ["git", "--no-optional-locks", "-C", str(repo_root), "cat-file", "--batch"],
            input=req,
            capture_output=True,
        )
        if proc.returncode == 0:
            buf = proc.stdout
            pos = 0
            n = len(buf)
            ok_parse = True
            for p in unique_paths:
                nl = buf.find(b"\n", pos)
                if nl < 0:
                    ok_parse = False
                    break
                header = buf[pos:nl].decode("utf-8", errors="replace")
                pos = nl + 1
                if header.endswith(" missing"):
                    out[p] = None
                    continue
                parts = header.split()
                if len(parts) < 3 or not parts[2].isdigit():
                    ok_parse = False
                    break
                size = int(parts[2])
                if pos + size > n:
                    ok_parse = False
                    break
                out[p] = buf[pos : pos + size]
                pos += size + 1  # trailing LF after blob payload
            if ok_parse and len(out) == len(unique_paths):
                return out
        return {p: None for p in unique_paths}
    for p in unique_paths:
        disk_path = repo_root / p
        out[p] = disk_path.read_bytes() if disk_path.is_file() else None
    return out


def _independence_ok(stmt: str) -> bool:
    low = stmt.lower()
    names_author = any(tok in low for tok in ("authored by", "written by", "wrote"))
    denies_self = any(
        tok in low
        for tok in (
            "wrote none",
            "authored none",
            "did not write",
            "did not author",
            "zero authorship",
        )
    )
    return bool(stmt.strip()) and names_author and denies_self


def validate_external_review(
    repo_root: Path,
    *,
    external_review_toml: Path | None = None,
    review_log_toml: Path | None = None,
    defs_root: Path | None = None,
    check_digests: bool = True,
    check_review_log: bool = True,
) -> dict[str, Any]:
    """Validate external_review.toml, recompute digests at recorded commit, and summarize rounds."""
    errors: list[str] = []
    ext_path = external_review_toml or (repo_root / "docs/provenance/external_review.toml")
    rl_path = review_log_toml or (repo_root / "docs/provenance/review_log.toml")
    defs_dir = defs_root or (repo_root / "planning/fable/beads/defs")

    raw_text = ext_path.read_text(encoding="utf-8")
    _check_no_forbidden_controls(raw_text, errors)
    doc = tomllib.loads(raw_text)
    _check_no_floats(doc, "external_review", errors)

    if doc.get("schema") != EXPECTED_SCHEMA:
        errors.append(f"expected schema {EXPECTED_SCHEMA!r}, got {doc.get('schema')!r}")

    reviewed_commit = str(doc.get("reviewed_commit", "")).strip()
    if not reviewed_commit:
        errors.append("missing reviewed_commit")

    stop_max_crit = doc.get("stop_rule_max_critical")
    stop_max_maj = doc.get("stop_rule_max_major")
    if type(stop_max_crit) is not int or type(stop_max_maj) is not int:
        errors.append("stop_rule_max_critical and stop_rule_max_major must be integers")
        stop_max_crit, stop_max_maj = 0, 3

    # Pre-Round-B planted negative control
    nc = doc.get("negative_control")
    nc_passed = False
    if not isinstance(nc, dict):
        errors.append("missing [negative_control] table")
    else:
        planted_count = nc.get("planted_count", 0)
        caught_count = nc.get("caught_count", 0)
        req_min = nc.get("required_min_caught", 2)
        plants = nc.get("plant", [])
        nc_before_ok = nc.get("executed_before_round") == "B"
        if not nc_before_ok:
            errors.append("negative_control.executed_before_round must be 'B'")
        nc_indep_ok = _independence_ok(str(nc.get("independence_statement", "")))
        if not nc_indep_ok:
            errors.append("negative_control.independence_statement missing author or non-authorship clause")
        if not isinstance(plants, list) or not all(isinstance(p, dict) for p in plants):
            errors.append("negative_control.plant must be a list of tables")
        elif (
            type(planted_count) is not int
            or type(caught_count) is not int
            or type(req_min) is not int
        ):
            errors.append("negative_control counts must be integers (not booleans)")
        else:
            if req_min < 2:
                errors.append(f"negative_control.required_min_caught must be >= 2 (got {req_min})")
            if len(plants) != planted_count or planted_count < 3:
                errors.append(f"negative_control must declare >=3 plants matching planted_count (got {len(plants)} vs {planted_count})")
            actual_caught = sum(1 for p in plants if p.get("caught") is True)
            if actual_caught != caught_count:
                errors.append(f"negative_control.caught_count ({caught_count}) != caught plants ({actual_caught})")
            effective_min = max(2, req_min)
            if caught_count < effective_min or req_min < 2 or not (nc.get("passed") is True):
                errors.append(f"pre-Round-B negative control failed: caught {caught_count} < required {effective_min}")
            elif (
                nc_before_ok
                and nc_indep_ok
                and actual_caught == caught_count
                and len(plants) == planted_count
                and planted_count >= 3
            ):
                nc_passed = True

    rounds_raw = doc.get("round", [])
    if not isinstance(rounds_raw, list):
        errors.append("`round` must be a list of tables")
        rounds: list[Any] = []
    else:
        rounds = rounds_raw
    last_idx_by_code: dict[str, int] = {}
    for idx, rnd in enumerate(rounds):
        if isinstance(rnd, dict):
            code_val = str(rnd.get("code", "")).strip()
            if code_val:
                last_idx_by_code[code_val] = idx
    prefetched_blobs: dict[str, bytes | None] = {}
    if check_digests and reviewed_commit:
        all_mat_paths = [
            str(mat.get("path", "")).strip()
            for idx, rnd in enumerate(rounds)
            if isinstance(rnd, dict)
            and idx == last_idx_by_code.get(str(rnd.get("code", "")).strip())
            and isinstance(rnd.get("material"), list)
            for mat in rnd.get("material", [])
            if isinstance(mat, dict) and str(mat.get("path", "")).strip()
        ]
        prefetched_blobs = _batch_read_files_at_commit(repo_root, reviewed_commit, all_mat_paths)
    seen_codes: set[str] = set()
    seen_log_rounds: set[int] = set()
    last_log_round_by_code: dict[str, int] = {}
    last_materials_by_code: dict[str, set[tuple[str, str, str, str, str]]] = {}
    seen_finding_ids: set[str] = set()
    round_summaries: list[dict[str, Any]] = []
    total_materials = 0
    digests_verified = 0
    total_open_critical = 0
    total_open_findings = 0
    total_findings = 0

    for idx, rnd in enumerate(rounds):
        if not isinstance(rnd, dict):
            errors.append(f"round[{idx}]: entry must be a table")
            continue
        code = str(rnd.get("code", "")).strip()
        if not code:
            errors.append(f"round[{idx}]: missing code")
            continue
        rl_round = rnd.get("review_log_round")
        if not isinstance(rl_round, int) or isinstance(rl_round, bool) or rl_round < 1:
            errors.append(f"round[{code}]: review_log_round must be a positive integer")
        else:
            if rl_round in seen_log_rounds:
                errors.append(f"round[{code}]: duplicate review_log_round {rl_round}")
            seen_log_rounds.add(rl_round)
            prev_n = last_log_round_by_code.get(code)
            if prev_n is not None and rl_round <= prev_n:
                errors.append(
                    f"round[{code}]: repeated round review_log_round {rl_round} must exceed prior {prev_n}"
                )
            last_log_round_by_code[code] = rl_round
        seen_codes.add(code)

        indep = str(rnd.get("independence_statement", ""))
        if not _independence_ok(indep):
            errors.append(f"round[{code}]: independence_statement must name author and state reviewer did not write text")

        charter = rnd.get("charter", [])
        if not isinstance(charter, list) or not charter or not all(isinstance(q, str) and q.strip() for q in charter):
            errors.append(f"round[{code}]: charter must be a non-empty list of strings")

        materials_raw = rnd.get("material", [])
        if not isinstance(materials_raw, list) or not materials_raw:
            errors.append(f"round[{code}]: material digest list must not be empty")
            materials: list[Any] = []
        else:
            materials = materials_raw
            # A round is repeated because its text was corrected (step 7 of N00-30);
            # mirrors RULE_ROUND_LINK_INVALID in crates/frob-conformance/src/external_review.rs.
            mat_entries = [
                (
                    str(mat.get("key", "")).strip(),
                    str(mat.get("path", "")).strip(),
                    str(mat.get("sha256", "")).strip(),
                    str(mat.get("milestone", "")).strip(),
                    str(mat.get("unit", "")).strip(),
                )
                for mat in materials
                if isinstance(mat, dict)
            ]
            prev_materials = last_materials_by_code.get(code)
            if prev_materials is not None and all(entry in prev_materials for entry in mat_entries):
                errors.append(
                    f"round[{code}]: repeated round read no material that changed since its previous run"
                )
            last_materials_by_code[code] = set(mat_entries)

        is_latest_for_code = idx == last_idx_by_code.get(code)
        for m_idx, mat in enumerate(materials):
            total_materials += 1
            if not isinstance(mat, dict):
                errors.append(f"round[{code}].material[{m_idx}]: entry must be a table")
                continue
            m_path = str(mat.get("path", "")).strip()
            m_sha = str(mat.get("sha256", "")).strip()
            if not m_path or not SHA256_RE.match(m_sha):
                errors.append(f"round[{code}].material[{m_idx}]: invalid path or sha256 digest")
                continue
            if check_digests and reviewed_commit and is_latest_for_code:
                raw_bytes = prefetched_blobs.get(m_path)
                if raw_bytes is None:
                    errors.append(f"round[{code}].material[{m_idx}]: unable to read `{m_path}` at {reviewed_commit}")
                else:
                    actual_sha = hashlib.sha256(raw_bytes).hexdigest()
                    if actual_sha != m_sha:
                        errors.append(
                            f"round[{code}].material[{m_idx}]: digest mismatch for `{m_path}` "
                            f"(recorded {m_sha[:12]} != recomputed {actual_sha[:12]})"
                        )
                    else:
                        digests_verified += 1

        sev_counts = {s: 0 for s in VALID_SEVERITIES}
        disp_counts = {d: 0 for d in VALID_DISPOSITIONS}
        open_count = 0
        open_crit = 0

        findings_raw = rnd.get("finding", [])
        if not isinstance(findings_raw, list):
            errors.append(f"round[{code}]: `finding` must be a list of tables")
            findings: list[Any] = []
        else:
            findings = findings_raw
        for f_idx, fnd in enumerate(findings):
            total_findings += 1
            if not isinstance(fnd, dict):
                errors.append(f"round[{code}].finding[{f_idx}]: entry must be a table")
                continue
            fid = str(fnd.get("id", "")).strip()
            if not fid:
                errors.append(f"round[{code}].finding[{f_idx}]: missing id")
            elif fid in seen_finding_ids:
                errors.append(f"round[{code}].finding[{f_idx}]: duplicate finding id {fid!r}")
            else:
                seen_finding_ids.add(fid)

            sev = str(fnd.get("severity", "")).strip()
            if sev not in VALID_SEVERITIES:
                errors.append(f"round[{code}].finding[{fid}]: invalid severity {sev!r}")
            else:
                sev_counts[sev] += 1

            disp = str(fnd.get("disposition", "")).strip()
            disp_ref = str(fnd.get("disposition_ref", "")).strip()
            if disp not in VALID_DISPOSITIONS:
                errors.append(f"round[{code}].finding[{fid}]: missing or invalid disposition {disp!r}")
            else:
                disp_counts[disp] += 1
                if disp == "applied" and not disp_ref:
                    errors.append(f"round[{code}].finding[{fid}]: applied finding requires non-empty disposition_ref")
                elif not disp_ref:
                    errors.append(f"round[{code}].finding[{fid}]: disposition `{disp}` requires non-empty disposition_ref")

            st = str(fnd.get("status", "")).strip()
            if st not in VALID_STATUSES:
                errors.append(f"round[{code}].finding[{fid}]: invalid status {st!r}")
            elif st == "open":
                open_count += 1
                total_open_findings += 1
                if sev == "critical":
                    open_crit += 1
                    total_open_critical += 1

        rec_counts = rnd.get("counts", {})
        if not isinstance(rec_counts, dict):
            errors.append(f"round[{code}]: counts must be a table")
            rec_counts = {}
        for sev in VALID_SEVERITIES:
            rec_val = rec_counts.get(sev)
            if type(rec_val) is not int or rec_val != sev_counts[sev]:
                errors.append(
                    f"round[{code}]: counts.{sev} ({rec_val}) != actual ({sev_counts[sev]})"
                )

        expected_stop = (sev_counts["critical"] <= stop_max_crit and sev_counts["major"] <= stop_max_maj)
        stop_val = rnd.get("stop_rule_met")
        if type(stop_val) is not bool or stop_val != expected_stop:
            errors.append(
                f"round[{code}]: stop_rule_met ({stop_val!r}) != expected ({expected_stop!r})"
            )

        round_summaries.append({
            "code": code,
            "review_log_round": rnd.get("review_log_round"),
            "material_count": len(materials),
            "findings_total": len(findings),
            "by_severity": sev_counts,
            "by_disposition": disp_counts,
            "open_findings": open_count,
            "open_critical": open_crit,
            "stop_rule_met": stop_val is True,
        })

    for req_code in REQUIRED_ROUNDS:
        if req_code not in seen_codes:
            errors.append(f"missing required external review round {req_code!r}")

    # Cross-check docs/provenance/review_log.toml rounds + LIM-04/LIM-05 standing
    if check_review_log:
        if not rl_path.is_file():
            errors.append(f"review_log.toml missing: {rl_path}")
        else:
            rl_doc = tomllib.loads(rl_path.read_text(encoding="utf-8"))
            rl_rounds_raw = rl_doc.get("round", [])
            rl_rounds_by_n = (
                {r.get("n"): r for r in rl_rounds_raw if isinstance(r, dict)}
                if isinstance(rl_rounds_raw, list)
                else {}
            )
            for rs in round_summaries:
                rn = rs["review_log_round"]
                if rn not in rl_rounds_by_n:
                    errors.append(f"review_log.toml missing linked round n={rn} for external Round {rs['code']}")
                else:
                    rtxt = str(rl_rounds_by_n[rn].get("findings", ""))
                    want = (
                        f"{rs['by_severity']['critical']} critical, "
                        f"{rs['by_severity']['major']} major, "
                        f"{rs['by_severity']['minor']} minor"
                    )
                    if not re.search(rf"(?<!\d){re.escape(want)}\b", rtxt):
                        errors.append(f"review_log.toml round {rn} findings text missing exact tally `{want}`")
            rl_limits_raw = rl_doc.get("limits", [])
            limits_by_id = (
                {l.get("id"): l for l in rl_limits_raw if isinstance(l, dict)}
                if isinstance(rl_limits_raw, list)
                else {}
            )
            for lid in ("LIM-04", "LIM-05"):
                lim = limits_by_id.get(lid)
                if not lim or lim.get("discharging_bead") != "standing" or lim.get("discharged_by") is not None:
                    errors.append(f"review_log.toml {lid} must remain standing")

    recomp = run_recompute(defs_dir)
    if not recomp["ok"]:
        for h in recomp["planted_process_hits"]:
            errors.append(f"planted process control hit [{h['plant']}] {h['file']}: {h['detail']}")
        if recomp["ka_checks_passed"] != recomp["ka_checks_total"]:
            errors.append("KA-001..KA-032 recomputation mismatch")
        if recomp["counterexamples_reproduced"] != recomp["counterexamples_total"]:
            errors.append("flagship counterexample recomputation mismatch")

    owner_proceed = str(doc.get("owner_proceed_decision", "")).strip()
    latest_by_code: dict[str, dict[str, Any]] = {}
    for rs in round_summaries:
        rn = rs.get("review_log_round")
        prev = latest_by_code.get(rs["code"])
        if prev is None or (type(rn) is int and type(prev.get("review_log_round")) is int and rn > prev["review_log_round"]):
            latest_by_code[rs["code"]] = rs
    core_rounds_meet_stop = all(
        c in latest_by_code and latest_by_code[c]["stop_rule_met"] for c in REQUIRED_ROUNDS
    )
    review_complete = (
        len(errors) == 0
        and nc_passed
        and all(c in seen_codes for c in REQUIRED_ROUNDS)
        and total_open_critical == 0
        and (core_rounds_meet_stop or bool(owner_proceed))
    )

    return {
        "ok": len(errors) == 0,
        "schema": doc.get("schema"),
        "reviewed_commit": reviewed_commit,
        "negative_control_passed": nc_passed,
        "rounds_recorded": len(round_summaries),
        "materials_total": total_materials,
        "digests_verified": digests_verified,
        "findings_total": total_findings,
        "open_findings": total_open_findings,
        "critical_findings_open": total_open_critical,
        "review_complete": review_complete,
        "owner_proceed_decision": owner_proceed,
        "rounds": round_summaries,
        "recompute_summary": {
            "ka_checks_passed": recomp["ka_checks_passed"],
            "ka_checks_total": recomp["ka_checks_total"],
            "counterexamples_reproduced": recomp["counterexamples_reproduced"],
            "counterexamples_total": recomp["counterexamples_total"],
            "planted_process_hits": len(recomp["planted_process_hits"]),
        },
        "errors": errors,
    }


def _print_table(rep: dict[str, Any]) -> None:
    print("Round | Log# | Materials | Critical | Major | Minor | Applied | Rejected | Deferred | OpenCrit | StopRule")
    print("------+------+-----------+----------+-------+-------+---------+----------+----------+----------+---------")
    for r in rep["rounds"]:
        s = r["by_severity"]
        d = r["by_disposition"]
        print(
            f"  {r['code']:3s} | {str(r['review_log_round']):4s} | {r['material_count']:9d} | "
            f"{s['critical']:8d} | {s['major']:5d} | {s['minor']:5d} | "
            f"{d['applied']:7d} | {d['rejected']:8d} | {d['deferred']:8d} | "
            f"{r['open_critical']:8d} | {str(r['stop_rule_met']):8s}"
        )
    print(
        f"\nSUMMARY: ok={rep['ok']} rounds_recorded={rep['rounds_recorded']} "
        f"digests_verified={rep['digests_verified']}/{rep['materials_total']} "
        f"findings_total={rep['findings_total']} critical_findings_open={rep['critical_findings_open']} "
        f"review_complete={rep['review_complete']}"
    )
    for err in rep["errors"]:
        print(f"ERROR: {err}", file=sys.stderr)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Validate N00-30 external review records")
    ap.add_argument("--repo-root", type=Path, default=Path(__file__).resolve().parents[3])
    ap.add_argument("--external-review-toml", type=Path, default=None)
    ap.add_argument("--review-log-toml", type=Path, default=None)
    ap.add_argument("--defs-root", type=Path, default=None)
    ap.add_argument("--skip-review-log", action="store_true")
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args(argv)

    rep = validate_external_review(
        args.repo_root.resolve(),
        external_review_toml=args.external_review_toml,
        review_log_toml=args.review_log_toml,
        defs_root=args.defs_root,
        check_review_log=not args.skip_review_log,
    )
    if args.json:
        print(json.dumps(rep, indent=2))
    else:
        _print_table(rep)
    return 0 if rep["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())

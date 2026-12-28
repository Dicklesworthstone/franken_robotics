#!/usr/bin/env python3
"""Schema, arithmetic, C061 conditioning, and review-log validator for N00-31.

Checks:
1. First-round file `planning/fable/mor/MOR_CLAIMS_AUDITED.jsonl` is byte-identical
   to its committed SHA-256 digest (`ROUND1_COMMITTED_SHA256`) and has 18 `NOT_AUDITED` rows.
2. Round-2 file `planning/fable/mor/MOR_CLAIMS_AUDIT_ROUND_2.jsonl` contains exactly
   those 18 claims with `audit_coverage == "AUDITED"`, leaving zero `NOT_AUDITED` claims.
3. Every record satisfies the strict audit schema:
   - closed `outcome` in {confirmed, partially-supported, hypothesis-grade, rejected, non-material}
     matching Round-1 `status` 1-to-1;
   - non-empty `audit_checks_performed` AND at least one of non-empty
     `audit_sources_reopened` or non-empty `audit_arithmetic` (negative control: an
     audit record with an outcome and no reopened source or arithmetic is rejected);
   - non-empty `corrected_statement` for `partially-supported` and `rejected`;
   - non-empty `experiment_bead` for `hypothesis-grade`;
   - non-empty `affected_beads` (each with `bead` and `change_ref`) for every outcome
     other than `confirmed` and `non-material`.
4. Every recomputed arithmetic value recorded in Round 2 matches `arithmetic.compute_all()`
   to exact rational or tight floating-point equality (catching planted wrong recomputations
   such as C053 with 1 byte/sample = 37.5 MB).
5. C061 is consistent with `PILOT-PT-20` in `crates/frob-conformance/registry/pilots.toml`
   and `receipts/pilots/`: if an N38a-11 result is on file, C061 must cite its receipt hash
   and copy `within_factor_10`; otherwise C061 must be `hypothesis-grade` naming `N38a-11`.
6. `docs/provenance/review_log.toml` contains an appended round whose outcome counts
   match Round 2 and sum to 18.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import re
import sys
import tomllib
from pathlib import Path
from typing import Any

# Support both `python3 -m tools.oracle.audit_claims.validate` and direct script execution.
try:
    from tools.oracle.audit_claims.arithmetic import (
        EXPECTED_ROUND2_IDS,
        ROUND1_COMMITTED_SHA256,
        ROUND1_LINE_COUNT,
        ROUND2_CLAIM_COUNT,
        compute_all,
    )
except ImportError:
    sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
    from tools.oracle.audit_claims.arithmetic import (
        EXPECTED_ROUND2_IDS,
        ROUND1_COMMITTED_SHA256,
        ROUND1_LINE_COUNT,
        ROUND2_CLAIM_COUNT,
        compute_all,
    )

OUTCOME_TO_STATUS: dict[str, str] = {
    "confirmed": "VERIFIED",
    "partially-supported": "PARTIALLY_SUPPORTED",
    "hypothesis-grade": "HYPOTHESIS",
    "rejected": "REJECTED",
    "non-material": "NON_MATERIAL",
}

ALLOWED_OUTCOMES: tuple[str, ...] = tuple(OUTCOME_TO_STATUS.keys())


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def load_jsonl(path: Path) -> list[dict[str, Any]]:
    records: list[dict[str, Any]] = []
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
        stripped = raw.strip()
        if not stripped:
            continue
        try:
            obj = json.loads(stripped)
        except json.JSONDecodeError as exc:
            raise ValueError(f"{path}:{lineno}: invalid JSON: {exc}") from exc
        if not isinstance(obj, dict):
            raise ValueError(f"{path}:{lineno}: JSONL row must be an object")
        records.append(obj)
    return records


def resolve_c061_conditioning(
    pilots_toml_path: Path,
    receipts_dir: Path,
) -> dict[str, Any]:
    """Read PILOT-PT-20 conditioning status from `pilots.toml` and `receipts/pilots/`.

    Returns a structured dict:
      - `result_on_file`: bool
      - `expected_outcome`: "hypothesis-grade" | "confirmed" | "rejected"
      - `receipt_hash`: str | None (when a result is on file)
      - `within_factor_10`: bool | None (when a result is on file)
      - `naming_bead`: "N38a-11"
    """
    data = tomllib.loads(pilots_toml_path.read_text(encoding="utf-8"))
    pilots = data.get("pilot", [])
    row20 = next((p for p in pilots if p.get("id") == "PILOT-PT-20"), None)
    if row20 is None:
        raise ValueError(f"PILOT-PT-20 missing from {pilots_toml_path}")

    results = row20.get("result") or []
    if not results:
        return {
            "result_on_file": False,
            "expected_outcome": "hypothesis-grade",
            "receipt_hash": None,
            "within_factor_10": None,
            "naming_bead": "N38a-11",
        }

    latest = results[-1]
    receipt_hash = latest.get("receipt") or latest.get("receipt_hash") or latest.get("digest")
    if not isinstance(receipt_hash, str) or not receipt_hash.strip():
        raise ValueError("PILOT-PT-20 result present without a receipt hash")

    hex_part = receipt_hash.split(":", 1)[1] if ":" in receipt_hash else receipt_hash
    within_factor_10: bool | None = latest.get("within_factor_10")

    receipt_path = receipts_dir / f"{hex_part}.json"
    if within_factor_10 is None and receipt_path.is_file():
        try:
            receipt_obj = json.loads(receipt_path.read_text(encoding="utf-8"))
        except json.JSONDecodeError as exc:
            raise ValueError(f"{receipt_path}: invalid receipt JSON: {exc}") from exc
        within_factor_10 = _extract_within_factor_10(receipt_obj)

    if not isinstance(within_factor_10, bool):
        raise ValueError(
            f"PILOT-PT-20 result {receipt_hash} does not carry a boolean `within_factor_10`"
        )

    return {
        "result_on_file": True,
        "expected_outcome": "confirmed" if within_factor_10 else "rejected",
        "receipt_hash": receipt_hash,
        "within_factor_10": within_factor_10,
        "naming_bead": "N38a-11",
    }


def _extract_within_factor_10(obj: Any) -> bool | None:
    """Extract boolean `within_factor_10` from a PILOT-PT-20 receipt JSON document."""
    if isinstance(obj, dict):
        if isinstance(obj.get("within_factor_10"), bool):
            return obj["within_factor_10"]
        if isinstance(obj.get("surveys"), list):
            flags: list[bool] = []
            for survey in obj["surveys"]:
                if not isinstance(survey, dict):
                    continue
                for kind in ("raw", "scaled"):
                    section = survey.get(kind)
                    if not isinstance(section, dict):
                        continue
                    comp = section.get("row20_comparison")
                    if isinstance(comp, dict) and isinstance(comp.get("within_factor_10"), bool):
                        flags.append(comp["within_factor_10"])
            if flags:
                return all(flags)
    return None


def _is_close(actual: Any, expected: float, rel_tol: float = 1e-6, abs_tol: float = 1e-9) -> bool:
    if isinstance(actual, bool) or not isinstance(actual, (int, float)):
        return False
    return math.isclose(float(actual), expected, rel_tol=rel_tol, abs_tol=abs_tol)


def _check_arithmetic_consistency(
    record: dict[str, Any],
    computed: dict[str, Any],
    errors: list[str],
) -> None:
    cid = record.get("claim_id", "<unknown>")
    vals = record.get("audit_computed_values")
    if cid not in computed:
        return
    if not isinstance(vals, dict) or not vals:
        errors.append(f"{cid}: missing `audit_computed_values` object for arithmetic claim")
        return

    ref = computed[cid]
    if cid == "C040":
        if not _is_close(vals.get("total_s"), 354.0):
            errors.append(f"C040: total_s expected 354, got {vals.get('total_s')!r}")
        if not _is_close(vals.get("non_training_s"), 54.0):
            errors.append(f"C040: non_training_s expected 54, got {vals.get('non_training_s')!r}")
        if not _is_close(vals.get("quadruped_cap"), ref["quadruped_cap"]["float"], rel_tol=1e-4):
            errors.append(
                f"C040: quadruped_cap expected {ref['quadruped_cap']['float']:.6f}, got {vals.get('quadruped_cap')!r}"
            )
    elif cid == "C045":
        if not _is_close(vals.get("world_steps"), ref["world_steps"]["float"]):
            errors.append(
                f"C045: world_steps expected {ref['world_steps']['float']}, got {vals.get('world_steps')!r}"
            )
        if not _is_close(vals.get("control_steps"), ref["control_steps"]["float"]):
            errors.append(
                f"C045: control_steps expected {ref['control_steps']['float']}, got {vals.get('control_steps')!r}"
            )
    elif cid == "C050":
        if not _is_close(
            vals.get("lowest_published_steps_per_tick"),
            float(ref["lowest_published_steps_per_tick"]),
        ):
            errors.append(
                f"C050: lowest_published_steps_per_tick expected {ref['lowest_published_steps_per_tick']}, "
                f"got {vals.get('lowest_published_steps_per_tick')!r}"
            )
        if not _is_close(
            vals.get("lowest_published_ratio_vs_policy"),
            ref["lowest_published_ratio_vs_policy"]["float"],
        ):
            errors.append(
                f"C050: lowest_published_ratio_vs_policy expected {ref['lowest_published_ratio_vs_policy']['float']}, "
                f"got {vals.get('lowest_published_ratio_vs_policy')!r}"
            )
    elif cid == "C053":
        if vals.get("bytes_per_sample") != 2:
            errors.append(
                f"C053: bytes_per_sample expected 2 (16-bit), got {vals.get('bytes_per_sample')!r}"
            )
        if not _is_close(vals.get("scene_mb"), ref["scene_mb"]["float"]):
            errors.append(
                f"C053: scene_mb expected {ref['scene_mb']['float']} MB, got {vals.get('scene_mb')!r}"
            )
        if not _is_close(vals.get("total_gb"), ref["total_gb"]["float"]):
            errors.append(
                f"C053: total_gb expected {ref['total_gb']['float']} GB, got {vals.get('total_gb')!r}"
            )
    elif cid == "C054":
        wh2 = ref["scenes"]["warehouse"]["2cm"]["dense_gb"]["float"]
        wh1 = ref["scenes"]["warehouse"]["1cm"]["dense_gb"]["float"]
        home2 = ref["scenes"]["home"]["2cm"]["dense_mb"]["float"]
        bldg2 = ref["scenes"]["building"]["2cm"]["dense_gb"]["float"]
        if not _is_close(vals.get("home_2cm_dense_mb"), home2):
            errors.append(f"C054: home_2cm_dense_mb expected {home2}, got {vals.get('home_2cm_dense_mb')!r}")
        if not _is_close(vals.get("warehouse_2cm_dense_gb"), wh2):
            errors.append(f"C054: warehouse_2cm_dense_gb expected {wh2}, got {vals.get('warehouse_2cm_dense_gb')!r}")
        if not _is_close(vals.get("warehouse_1cm_dense_gb"), wh1):
            errors.append(f"C054: warehouse_1cm_dense_gb expected {wh1}, got {vals.get('warehouse_1cm_dense_gb')!r}")
        if not _is_close(vals.get("building_2cm_dense_gb"), bldg2):
            errors.append(f"C054: building_2cm_dense_gb expected {bldg2}, got {vals.get('building_2cm_dense_gb')!r}")
    elif cid == "C055":
        if not _is_close(vals.get("quantum_mm"), ref["quantum_mm"]["float"], rel_tol=1e-4):
            errors.append(
                f"C055: quantum_mm expected {ref['quantum_mm']['float']:.6f}, got {vals.get('quantum_mm')!r}"
            )
        if not _is_close(vals.get("force_quantum_n"), ref["force_quantum_n"]["float"], rel_tol=1e-4):
            errors.append(
                f"C055: force_quantum_n expected {ref['force_quantum_n']['float']:.6f}, got {vals.get('force_quantum_n')!r}"
            )
    elif cid == "C060":
        raw_lo = ref["near_rigid_raw"]["exact_lo"]["float"]
        raw_hi = ref["near_rigid_raw"]["exact_hi"]["float"]
        sc_lo = ref["near_rigid_scaled"]["exact_lo"]["float"]
        sc_hi = ref["near_rigid_scaled"]["exact_hi"]["float"]
        if not _is_close(vals.get("near_rigid_raw_lo"), raw_lo, rel_tol=1e-3):
            errors.append(f"C060: near_rigid_raw_lo expected {raw_lo:.6f}, got {vals.get('near_rigid_raw_lo')!r}")
        if not _is_close(vals.get("near_rigid_raw_hi"), raw_hi, rel_tol=1e-3):
            errors.append(f"C060: near_rigid_raw_hi expected {raw_hi:.6f}, got {vals.get('near_rigid_raw_hi')!r}")
        if not _is_close(vals.get("near_rigid_scaled_lo"), sc_lo, rel_tol=1e-3):
            errors.append(f"C060: near_rigid_scaled_lo expected {sc_lo:.6f}, got {vals.get('near_rigid_scaled_lo')!r}")
        if not _is_close(vals.get("near_rigid_scaled_hi"), sc_hi, rel_tol=1e-3):
            errors.append(f"C060: near_rigid_scaled_hi expected {sc_hi:.6f}, got {vals.get('near_rigid_scaled_hi')!r}")
    elif cid == "C087":
        if not _is_close(vals.get("quad_target_us"), ref["quad_target_us"]["float"]):
            errors.append(
                f"C087: quad_target_us expected {ref['quad_target_us']['float']}, got {vals.get('quad_target_us')!r}"
            )
    elif cid == "C089":
        if not _is_close(vals.get("overall_gain"), ref["overall_gain"]["float"], rel_tol=1e-4):
            errors.append(
                f"C089: overall_gain expected {ref['overall_gain']['float']:.6f}, got {vals.get('overall_gain')!r}"
            )


def _extract_count_before(text: str, label: str) -> int | None:
    pattern = re.compile(rf"\b(\d+)\s+{re.escape(label)}\b", re.IGNORECASE)
    match = pattern.search(text)
    return int(match.group(1)) if match else None


def validate_review_log_round(
    review_log_path: Path,
    expected_counts: dict[str, int],
) -> tuple[int | None, list[str]]:
    """Verify `docs/provenance/review_log.toml` has an N00-31 round matching counts summing to 18."""
    errors: list[str] = []
    if not review_log_path.is_file():
        return None, [f"review_log missing: {review_log_path}"]
    data = tomllib.loads(review_log_path.read_text(encoding="utf-8"))
    rounds = data.get("round", [])
    if not isinstance(rounds, list):
        return None, ["review_log.toml `round` must be a list of tables"]
    by_rounds = [r for r in rounds if isinstance(r, dict) and "N00-31" in str(r.get("by", ""))]
    n0031_rounds = by_rounds or [
        r for r in rounds if isinstance(r, dict) and "N00-31" in str(r.get("examined", ""))
    ]
    if not n0031_rounds:
        return None, ["review_log.toml has no round attributed to N00-31"]
    rec = n0031_rounds[-1]
    rec_n = rec.get("n")
    if type(rec_n) is not int:
        errors.append(f"review_log N00-31 round has non-integer `n`: {rec_n!r}")
        rec_n = None
    findings = str(rec.get("findings", ""))
    ps_hyphen = _extract_count_before(findings, "partially-supported")
    parsed = {
        "confirmed": _extract_count_before(findings, "confirmed"),
        "partially-supported": (
            ps_hyphen
            if ps_hyphen is not None
            else _extract_count_before(findings, "partially supported")
        ),
        "hypothesis-grade": _extract_count_before(findings, "hypothesis-grade"),
        "rejected": _extract_count_before(findings, "rejected"),
        "non-material": _extract_count_before(findings, "non-material"),
    }
    for outcome, exp_val in expected_counts.items():
        got = parsed[outcome]
        if got != exp_val:
            errors.append(
                f"review_log round {rec.get('n')}: outcome `{outcome}` count {got!r} != round-2 count {exp_val}"
            )
    if all(isinstance(v, int) for v in parsed.values()):
        total = sum(v for v in parsed.values() if isinstance(v, int))
        if total != ROUND2_CLAIM_COUNT:
            errors.append(
                f"review_log round {rec.get('n')}: outcome counts sum to {total}, expected {ROUND2_CLAIM_COUNT}"
            )
    return rec_n, errors


def validate_all(
    repo_root: Path,
    round1_path: Path | None = None,
    round2_path: Path | None = None,
    pilots_toml_path: Path | None = None,
    receipts_dir: Path | None = None,
    review_log_path: Path | None = None,
) -> dict[str, Any]:
    """Run every N00-31 validation check and return a structured report."""
    r1_path = round1_path or (repo_root / "planning/fable/mor/MOR_CLAIMS_AUDITED.jsonl")
    r2_path = round2_path or (repo_root / "planning/fable/mor/MOR_CLAIMS_AUDIT_ROUND_2.jsonl")
    p_path = pilots_toml_path or (repo_root / "crates/frob-conformance/registry/pilots.toml")
    rcpt_dir = receipts_dir or (repo_root / "receipts/pilots")
    rev_path = review_log_path or (repo_root / "docs/provenance/review_log.toml")

    errors: list[str] = []
    computed = compute_all()

    # 1. Round-1 immutability check.
    if not r1_path.is_file():
        return {"ok": False, "errors": [f"round-1 file missing: {r1_path}"]}
    r1_sha = sha256_file(r1_path)
    if r1_sha != ROUND1_COMMITTED_SHA256:
        errors.append(
            f"round-1 file modified: sha256 {r1_sha} != committed {ROUND1_COMMITTED_SHA256}"
        )
    r1_rows = load_jsonl(r1_path)
    if len(r1_rows) != ROUND1_LINE_COUNT:
        errors.append(f"round-1 row count {len(r1_rows)} != expected {ROUND1_LINE_COUNT}")
    r1_not_audited_ids = [
        r["claim_id"] for r in r1_rows if r.get("audit_coverage") == "NOT_AUDITED"
    ]
    if tuple(r1_not_audited_ids) != EXPECTED_ROUND2_IDS:
        errors.append(
            f"round-1 NOT_AUDITED ids {r1_not_audited_ids} != expected {list(EXPECTED_ROUND2_IDS)}"
        )

    # 2. Round-2 schema, evidence, arithmetic, and coverage checks.
    if not r2_path.is_file():
        errors.append(f"round-2 file missing: {r2_path}")
        return {"ok": False, "round1_sha256": r1_sha, "errors": errors}

    r2_rows = load_jsonl(r2_path)
    seen_ids: list[str] = []
    counts: dict[str, int] = {k: 0 for k in ALLOWED_OUTCOMES}
    claim_summaries: list[dict[str, Any]] = []

    c061_cond = resolve_c061_conditioning(p_path, rcpt_dir)

    for idx, rec in enumerate(r2_rows, start=1):
        cid = rec.get("claim_id")
        if not isinstance(cid, str) or not cid:
            errors.append(f"row {idx}: missing non-empty claim_id")
            continue
        if cid in seen_ids:
            errors.append(f"{cid}: duplicate claim_id in round-2 file")
        seen_ids.append(cid)

        if rec.get("audit_coverage") != "AUDITED":
            errors.append(f"{cid}: audit_coverage must be 'AUDITED', got {rec.get('audit_coverage')!r}")

        outcome = rec.get("outcome")
        if outcome not in OUTCOME_TO_STATUS:
            errors.append(
                f"{cid}: invalid outcome {outcome!r}; expected one of {list(ALLOWED_OUTCOMES)}"
            )
            continue
        counts[outcome] += 1

        expected_status = OUTCOME_TO_STATUS[outcome]
        if rec.get("status") != expected_status:
            errors.append(
                f"{cid}: status {rec.get('status')!r} does not match outcome {outcome!r} (expected {expected_status!r})"
            )

        # Negative control 1: outcome with no reopened source AND no arithmetic is rejected.
        sources = rec.get("audit_sources_reopened")
        arith = rec.get("audit_arithmetic")
        checks = rec.get("audit_checks_performed")
        has_sources = isinstance(sources, list) and any(
            isinstance(s, str) and s.strip() for s in sources
        )
        has_arith = isinstance(arith, str) and bool(arith.strip())
        has_checks = isinstance(checks, list) and any(
            isinstance(c, str) and c.strip() for c in checks
        )
        if not has_checks:
            errors.append(f"{cid}: audit_checks_performed must be a non-empty list of strings")
        if not (has_sources or has_arith):
            errors.append(
                f"{cid}: audit record carries outcome {outcome!r} with no reopened source or arithmetic"
            )

        if outcome in ("partially-supported", "rejected"):
            corr = rec.get("corrected_statement")
            if not isinstance(corr, str) or not corr.strip():
                errors.append(f"{cid}: outcome {outcome!r} requires a non-empty corrected_statement")

        if outcome == "hypothesis-grade":
            exp_bead = rec.get("experiment_bead")
            if not isinstance(exp_bead, str) or not exp_bead.strip():
                errors.append(f"{cid}: hypothesis-grade claim must name `experiment_bead`")

        if outcome not in ("confirmed", "non-material"):
            affected = rec.get("affected_beads")
            if not isinstance(affected, list) or not affected:
                errors.append(
                    f"{cid}: outcome {outcome!r} must list non-empty `affected_beads` with change_ref"
                )
            else:
                for b_idx, item in enumerate(affected):
                    if (
                        not isinstance(item, dict)
                        or not isinstance(item.get("bead"), str)
                        or not item["bead"].strip()
                        or not isinstance(item.get("change_ref"), str)
                        or not item["change_ref"].strip()
                    ):
                        errors.append(
                            f"{cid}: affected_beads[{b_idx}] must carry non-empty `bead` and `change_ref`"
                        )

        _check_arithmetic_consistency(rec, computed, errors)

        if cid == "C061":
            if outcome != c061_cond["expected_outcome"]:
                errors.append(
                    f"C061: outcome {outcome!r} disagrees with PILOT-PT-20 state "
                    f"(expected {c061_cond['expected_outcome']!r})"
                )
            if c061_cond["result_on_file"]:
                if rec.get("conditioning_receipt_hash") != c061_cond["receipt_hash"]:
                    errors.append(
                        f"C061: conditioning_receipt_hash {rec.get('conditioning_receipt_hash')!r} "
                        f"!= PILOT-PT-20 hash {c061_cond['receipt_hash']!r}"
                    )
                if rec.get("within_factor_10") is not c061_cond["within_factor_10"]:
                    errors.append(
                        f"C061: within_factor_10 {rec.get('within_factor_10')!r} "
                        f"!= PILOT-PT-20 value {c061_cond['within_factor_10']!r}"
                    )
            elif rec.get("experiment_bead") != "N38a-11":
                errors.append(
                    f"C061: without PILOT-PT-20 result on file, experiment_bead must be 'N38a-11', "
                    f"got {rec.get('experiment_bead')!r}"
                )

        claim_summaries.append(
            {
                "claim_id": cid,
                "outcome": outcome,
                "status": rec.get("status"),
                "experiment_bead": rec.get("experiment_bead"),
                "sources_reopened_count": len(sources) if isinstance(sources, list) else 0,
                "sources_reopened": sources if isinstance(sources, list) else [],
                "computed_values": rec.get("audit_computed_values"),
                "affected_beads": [
                    item["bead"]
                    for item in (rec.get("affected_beads") or [])
                    if isinstance(item, dict) and isinstance(item.get("bead"), str)
                ],
            }
        )

    if set(seen_ids) != set(EXPECTED_ROUND2_IDS) or len(seen_ids) != ROUND2_CLAIM_COUNT:
        missing = sorted(set(EXPECTED_ROUND2_IDS) - set(seen_ids))
        extra = sorted(set(seen_ids) - set(EXPECTED_ROUND2_IDS))
        errors.append(
            f"round-2 claim set mismatch (count={len(seen_ids)}, missing={missing}, extra={extra})"
        )

    remaining_not_audited = sorted(set(r1_not_audited_ids) - set(seen_ids))
    if remaining_not_audited:
        errors.append(f"claims remaining NOT_AUDITED: {remaining_not_audited}")

    if sum(counts.values()) != ROUND2_CLAIM_COUNT:
        errors.append(f"outcome counts sum to {sum(counts.values())}, expected {ROUND2_CLAIM_COUNT}")

    review_round, rev_errors = validate_review_log_round(rev_path, counts)
    errors.extend(rev_errors)

    return {
        "ok": len(errors) == 0,
        "round1_sha256": r1_sha,
        "round1_sha256_matches": r1_sha == ROUND1_COMMITTED_SHA256,
        "round2_count": len(r2_rows),
        "remaining_not_audited": len(remaining_not_audited),
        "counts": counts,
        "counts_sum": sum(counts.values()),
        "review_log_round": review_round,
        "c061_conditioning": c061_cond,
        "claims": claim_summaries,
        "errors": errors,
    }


def format_outcome_table(report: dict[str, Any]) -> str:
    lines = [
        "| Claim | Outcome | Status | Experiment bead | Sources | Affected beads |",
        "|---|---|---|---|---:|---|",
    ]
    for item in report.get("claims", []):
        exp = item.get("experiment_bead") or "—"
        beads = ", ".join(item.get("affected_beads") or []) or "—"
        lines.append(
            f"| {item['claim_id']} | {item['outcome']} | {item['status']} | {exp} | "
            f"{item['sources_reopened_count']} | {beads} |"
        )
    counts = report.get("counts", {})
    summary_parts = [f"{counts.get(k, 0)} {k}" for k in ALLOWED_OUTCOMES]
    lines.append("")
    lines.append(
        f"Summary (round {report.get('review_log_round')}): "
        + ", ".join(summary_parts)
        + f" (total={report.get('counts_sum')}, remaining_not_audited={report.get('remaining_not_audited')})."
    )
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", type=Path, default=Path(__file__).resolve().parents[3])
    parser.add_argument("--round1", type=Path, default=None)
    parser.add_argument("--round2", type=Path, default=None)
    parser.add_argument("--pilots-toml", type=Path, default=None)
    parser.add_argument("--receipts-dir", type=Path, default=None)
    parser.add_argument("--review-log", type=Path, default=None)
    parser.add_argument("--json", action="store_true", help="Emit JSON report.")
    parser.add_argument("--print-table", action="store_true", help="Print Markdown outcome table.")
    args = parser.parse_args()

    try:
        report = validate_all(
            repo_root=args.repo_root,
            round1_path=args.round1,
            round2_path=args.round2,
            pilots_toml_path=args.pilots_toml,
            receipts_dir=args.receipts_dir,
            review_log_path=args.review_log,
        )
    except Exception as exc:  # noqa: BLE001
        err_report = {"ok": False, "errors": [str(exc)]}
        if args.json:
            print(json.dumps(err_report, indent=2, sort_keys=True))
        else:
            print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    elif args.print_table or report["ok"]:
        print(format_outcome_table(report))
        if not report["ok"]:
            for err in report["errors"]:
                print(f"FAIL: {err}", file=sys.stderr)
    else:
        for err in report["errors"]:
            print(f"FAIL: {err}", file=sys.stderr)

    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())

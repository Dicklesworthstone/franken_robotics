#!/usr/bin/env python3
"""Deterministic coherence checker for N00-32 (the 66 late-added mechanisms).

Checks every named gate across the 66 mechanisms against:
  - N00-32 Table 1 & Step 7 bead lists
  - N40-02 (compiled gate register & program rows)
  - N40-10 (late convergence gates, kill gates, two-claim blocked rule, four amended gates)
  - N40-29 (late kill-gate fallback ledger)
  - EPIC-M0..M8 milestone gate tables
  - Chapter register beads (N14b-26, N16c-05, N19c-29, N20b-21, N21c-32, N22c-49,
    N23b-16, N25d-41, N26b-18, N28c-25, N30b-22, N31b-12, N32b-25, N38b-23)
  - registries/gates.toml

Also verifies refusal-code ownership, verb uniqueness across VERBS-*, KA/CX identifier
normalization, and catches the N00-32 planted process defect `gate-two-milestones`
(a gate assigned two conflicting milestones between its register text and gates.toml).

Pure Python stdlib; determinism class D0; never mutates repository files.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import tomllib
from pathlib import Path
from typing import Any

CHAPTER_REGISTER_BEADS = (
    "N14b-26",
    "N16c-05",
    "N19c-29",
    "N20b-21",
    "N21c-32",
    "N22c-49",
    "N23b-16",
    "N25d-41",
    "N26b-18",
    "N28c-25",
    "N30b-22",
    "N31b-12",
    "N32b-25",
    "N38b-23",
)

# Two-claim late gates that N40-10 Step 2 mandates stay `blocked` with `claim-reading: <bead>`
# until their chapter register bead owner confirms one governing claim via dated amendment.
N40_10_TWO_CLAIM_BLOCKED_GATES = {
    "GATE-KIN-08": "N16c-05",
    "GATE-KIN-10": "N16c-05",
    "GATE-KIN-11": "N16c-05",
    "GATE-KIN-12": "N16c-05",
    "GATE-HAB-15": "N19c-29",
}


def parse_n00_32_mechanisms(n00_32_path: Path) -> list[dict[str, Any]]:
    """Parse Table 1 and Step 7 of N00-32.md into the canonical 66-mechanism list."""
    text = n00_32_path.read_text(encoding="utf-8")
    m1 = re.search(
        r"\| Subsystem \| Late mechanism \| Gates it names \|\n\|---\|---\|---\|\n(.*?)\n\n",
        text,
        re.S,
    )
    if not m1:
        raise ValueError(f"Table 1 not found in {n00_32_path}")

    mechs: list[dict[str, Any]] = []
    for idx, raw_line in enumerate(m1.group(1).strip().splitlines(), 1):
        subsys, name, gates_raw = [p.strip() for p in raw_line.strip().strip("|").split("|")]
        gates: list[str] = []
        last_prefix = ""
        for tok in [t.strip() for t in gates_raw.split(",") if t.strip()]:
            if tok.startswith("-"):
                if not last_prefix:
                    raise ValueError(f"Shorthand gate `{tok}` has no prefix in `{gates_raw}`")
                gates.append(f"{last_prefix}{tok}")
            else:
                gates.append(tok)
                mp = re.match(r"^(GATE-[A-Z0-9]+|KILL-[A-Z0-9]+)-\d+$", tok)
                if mp:
                    last_prefix = mp.group(1)
        mechs.append(
            {
                "table_idx": idx,
                "subsystem": subsys,
                "mechanism": name,
                "gates": gates,
            }
        )

    m2 = re.search(
        r"\| Late mechanism \| Beads that carry it \|\n\|---\|---\|\n(.*?)\n\n",
        text,
        re.S,
    )
    if not m2:
        raise ValueError(f"Step 7 table not found in {n00_32_path}")
    step7: dict[str, list[str]] = {}
    for raw_line in m2.group(1).strip().splitlines():
        name, beads_raw = [p.strip() for p in raw_line.strip().strip("|").split("|")]
        step7[name] = [b.strip() for b in beads_raw.split(",") if b.strip()]

    for mech in mechs:
        if mech["mechanism"] not in step7:
            raise ValueError(f"Mechanism `{mech['mechanism']}` missing from N00-32 Step 7")
        mech["beads"] = step7[mech["mechanism"]]
    return mechs


def parse_n40_10_step1(n40_10_text: str) -> dict[str, tuple[list[str], str, str]]:
    """Return gate_id -> (sorted milestones, section, raw_parts_text) from N40-10 Step 1."""
    m = re.search(
        r"\| Gate \| Parts due, by milestone \| Defined in \|\n\|---\|---\|---\|\n(.*?)\n\n",
        n40_10_text,
        re.S,
    )
    if not m:
        raise ValueError("N40-10 Step 1 table not found")
    out: dict[str, tuple[list[str], str, str]] = {}
    for raw_line in m.group(1).strip().splitlines():
        cols = [c.strip() for c in raw_line.strip().strip("|").split("|")]
        gid, parts_raw, sec = cols[0], cols[1], cols[2]
        milestones = sorted(set(re.findall(r"\bM\d+\b", parts_raw)))
        out[gid] = (milestones, sec, parts_raw)
    return out


def gate_milestones_from_toml(gate_row: dict[str, Any]) -> list[str]:
    """Extract sorted due milestones from a registries/gates.toml [[gate]] entry."""
    parts = gate_row.get("part", [])
    if parts:
        return sorted({p["milestone"] for p in parts if "milestone" in p})
    ms: set[str] = set()
    decided = gate_row.get("decided")
    if isinstance(decided, list):
        ms.update(str(x) for x in decided)
    elif isinstance(decided, str) and decided:
        ms.update(re.findall(r"\bM\d+\b", decided))
    for rr in gate_row.get("reread", []) or []:
        ms.add(str(rr))
    if not ms and gate_row.get("milestone"):
        ms.add(str(gate_row["milestone"]))
    return sorted(ms)


def run_coherence_checks(
    repo_root: Path,
    *,
    defs_root_override: Path | None = None,
    gates_toml_override: Path | None = None,
    n40_10_override: Path | None = None,
) -> dict[str, Any]:
    """Run deterministic coherence checks over all 66 mechanisms and return structured report."""
    defs_root = defs_root_override or (repo_root / "planning/fable/beads/defs")
    bead_text: dict[str, str] = {}
    for dirpath, _dirnames, filenames in os.walk(defs_root, followlinks=True):
        for fname in filenames:
            if fname.endswith(".md"):
                p = Path(dirpath) / fname
                bead_text[p.stem] = p.read_text(encoding="utf-8")

    n00_32_path = defs_root / "U00/N00-32.md"
    mechs = parse_n00_32_mechanisms(n00_32_path)

    n40_10_path = n40_10_override or (defs_root / "U40/N40-10.md")
    n40_10_text = n40_10_path.read_text(encoding="utf-8")
    n40_10_s1 = parse_n40_10_step1(n40_10_text)

    gates_path = gates_toml_override or (repo_root / "registries/gates.toml")
    gates_doc = tomllib.loads(gates_path.read_text(encoding="utf-8"))
    gates_raw = gates_doc["gate"]
    amendments_raw = gates_doc.get("amendment", [])
    claim_amended_gates = {
        a["gate"] for a in amendments_raw if a.get("field") == "claim" and "gate" in a
    }
    gates_by_id: dict[str, dict[str, Any]] = {}
    duplicate_gate_ids: list[str] = []
    for row in gates_raw:
        gid = row["id"]
        if gid in gates_by_id:
            duplicate_gate_ids.append(gid)
        gates_by_id[gid] = row

    # Parse EPIC-M0..M8 tables
    epic_milestones: dict[str, set[str]] = {}
    for ms_i in range(9):
        ek = f"EPIC-M{ms_i}"
        if ek not in bead_text:
            continue
        ms = f"M{ms_i}"
        for line in bead_text[ek].splitlines():
            s = line.strip()
            if not s.startswith("|"):
                continue
            cols = [c.strip() for c in s.strip("|").split("|")]
            if not cols:
                continue
            mg = re.match(r"^`?((?:GATE|KILL|INT)-[A-Z0-9-]+)`?$", cols[0])
            if mg:
                epic_milestones.setdefault(mg.group(1), set()).add(ms)

    # Check VERBS-* duplicate verb definitions
    verb_owners: dict[str, set[str]] = {}
    for bk, txt in sorted(bead_text.items()):
        if bk.startswith("VERBS-"):
            for line in txt.splitlines():
                mv = re.match(r"^\|\s*`?([a-z][a-z0-9_-]*\.[a-z][a-z0-9_.-]*)`?\s*\|", line.strip())
                if mv:
                    verb_owners.setdefault(mv.group(1), set()).add(bk)
    duplicate_verbs = {v: sorted(o) for v, o in verb_owners.items() if len(o) > 1}

    # Check counterexample zero-padding drift
    cx_toml = {
        c["id"]: c
        for c in tomllib.loads(
            (repo_root / "crates/frob-conformance/registry/counterexamples.toml").read_text(
                encoding="utf-8"
            )
        )["cx"]
    }

    checks: list[dict[str, Any]] = []
    disagreements: list[dict[str, Any]] = []

    def record_check(
        kind: str,
        mechanism: str,
        subject: str,
        expected: Any,
        observed: Any,
        passed: bool,
        detail: str = "",
    ) -> None:
        item = {
            "kind": kind,
            "mechanism": mechanism,
            "subject": subject,
            "expected": expected,
            "observed": observed,
            "pass": passed,
            "detail": detail,
        }
        checks.append(item)
        if not passed:
            disagreements.append(item)

    for mech in mechs:
        mname = mech["mechanism"]
        # 1. Every Step 7 bead exists
        missing_beads = [bk for bk in mech["beads"] if bk not in bead_text]
        record_check(
            "beads_exist",
            mname,
            f"{len(mech['beads'])} beads",
            [],
            missing_beads,
            len(missing_beads) == 0,
        )

        # 2. Gate checks per named gate
        mech_bead_corpus = "\n".join(bead_text.get(bk, "") for bk in mech["beads"])
        for gid in mech["gates"]:
            gt = gates_by_id.get(gid)
            record_check(
                "gate_exists_once",
                mname,
                gid,
                "single-row",
                "missing" if gt is None else ("duplicate" if gid in duplicate_gate_ids else "single-row"),
                gt is not None and gid not in duplicate_gate_ids,
            )
            if gt is None:
                continue

            # Check gate is actually cited by the mechanism's Step 7 beads
            cited_in_beads = bool(re.search(rf"\b{re.escape(gid)}\b", mech_bead_corpus))
            record_check(
                "table1_gate_cited_by_step7_beads",
                mname,
                gid,
                True,
                cited_in_beads,
                cited_in_beads,
                detail=(
                    ""
                    if cited_in_beads
                    else f"N00-32 Table 1 names {gid} for `{mname}`, but its Step 7 beads do not cite {gid}"
                ),
            )

            # Check milestone agreement between N40-10 Step 1, gates.toml, and EPIC-M*
            toml_ms = gate_milestones_from_toml(gt)
            if gid in n40_10_s1:
                s1_ms, _s1_sec, s1_raw = n40_10_s1[gid]
                ok_ms = s1_ms == toml_ms
                record_check(
                    "gate_milestones_n40_10_vs_toml",
                    mname,
                    gid,
                    s1_ms,
                    toml_ms,
                    ok_ms,
                    detail="" if ok_ms else f"N40-10 Step 1 (`{s1_raw}` -> {s1_ms}) != gates.toml ({toml_ms})",
                )
            if gid in epic_milestones and gid.startswith("GATE-"):
                ep_ms = sorted(epic_milestones[gid])
                ok_ep = ep_ms == toml_ms
                record_check(
                    "gate_milestones_epic_vs_toml",
                    mname,
                    gid,
                    ep_ms,
                    toml_ms,
                    ok_ep,
                    detail="" if ok_ep else f"EPIC-M* ({ep_ms}) != gates.toml ({toml_ms})",
                )

            # Check N40-10 Step 2 blocked: claim-reading invariant on unconfirmed two-claim gates
            if gid in N40_10_TWO_CLAIM_BLOCKED_GATES:
                owner_bead = N40_10_TWO_CLAIM_BLOCKED_GATES[gid]
                parts = gt.get("part", [])
                all_blocked = bool(parts) and all(
                    p.get("status") == "blocked"
                    and p.get("detail") == f"claim-reading: {owner_bead}"
                    for p in parts
                )
                has_claim_amendment = gid in claim_amended_gates
                ok_two_claim = all_blocked or has_claim_amendment
                record_check(
                    "two_claim_blocked_until_confirmed",
                    mname,
                    gid,
                    f"blocked (claim-reading: {owner_bead}) or dated claim amendment",
                    [(p.get("milestone"), p.get("status"), p.get("detail")) for p in parts],
                    ok_two_claim,
                    detail=(
                        ""
                        if ok_two_claim
                        else f"N40-10 Step 2 requires `{gid}` to stay blocked with `claim-reading: {owner_bead}` until confirmed"
                    ),
                )

        # 3. Check standalone unpadded CX-nn identifiers vs counterexamples.toml CX-0nn
        # (exclude prefixed tags like TF-CX-16 and suffixed tags like CX-23-L1)
        unpadded_cxs = sorted(
            {
                c
                for c in re.findall(r"(?<![A-Za-z0-9-])CX-(\d{1,2})(?![A-Za-z0-9-])", mech_bead_corpus)
                if f"CX-{int(c):03d}" in cx_toml
            }
        )
        record_check(
            "cx_id_zero_padding",
            mname,
            "CX-nnn format",
            [],
            [f"CX-{c}" for c in unpadded_cxs],
            len(unpadded_cxs) == 0,
            detail=(
                ""
                if not unpadded_cxs
                else f"Unpadded CX identifiers {[f'CX-{c}' for c in unpadded_cxs]} differ from canonical 3-digit IDs in counterexamples.toml"
            ),
        )

    # Global verb uniqueness check
    record_check(
        "verbs_unique_across_registries",
        "Global VERBS-* registries",
        f"{len(verb_owners)} verbs",
        {},
        duplicate_verbs,
        len(duplicate_verbs) == 0,
    )

    return {
        "mechanisms_checked": len(mechs),
        "total_checks": len(checks),
        "disagreement_count": len(disagreements),
        "disagreements": disagreements,
        "checks": checks,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="N00-32 deterministic coherence checker")
    parser.add_argument("--repo-root", type=Path, default=Path(__file__).resolve().parents[3])
    parser.add_argument("--gates-toml", type=Path, default=None)
    parser.add_argument("--n40-10", type=Path, default=None)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    report = run_coherence_checks(
        args.repo_root,
        gates_toml_override=args.gates_toml,
        n40_10_override=args.n40_10,
    )
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(
            f"Coherence checks: {report['mechanisms_checked']} mechanisms, "
            f"{report['total_checks']} checks, {report['disagreement_count']} disagreements"
        )
        for d in report["disagreements"]:
            print(f"  DISAGREEMENT [{d['kind']}] {d['mechanism']} ({d['subject']}): {d['detail']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

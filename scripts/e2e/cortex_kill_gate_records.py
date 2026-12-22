"""Check Cortex decision text against the register and its cited ADRs (N23b-16).

The register validator owns decision history, application of fired decisions,
and receipt validation. This check also reads the actual text of each ADR.
"""

from __future__ import annotations

import re
import sys
import tomllib
from pathlib import Path

# Use the same plain BLAKE3 as register::kill::kill_row_seed_hash.
sys.path.insert(
    0, str(Path(__file__).resolve().parents[2] / "tools/oracle/design_canon")
)
from blake3_ref import hash_hex

KILLS = frozenset(
    {
        "KILL-EQUIV",
        "KILL-LEARNKERN",
        "KILL-FAMILY",
        "KILL-INHERIT",
        "KILL-DISTILL",
        "KILL-ALTALGO",
        "KILL-GATREE",
        "KILL-GYMADAPT",
        "KILL-SHORTGRAD",
    }
)
OUTCOMES = frozenset({"fired", "not-fired", "not-reached", "deferred"})


def require(condition: bool, key: str, problem: str) -> None:
    if not condition:
        raise ValueError(f"{key}: {problem}")


def session_id(value: str) -> str:
    """Match register::validate::is_session_implementer (INV-GAUNT-05)."""
    return value.strip().removeprefix("session:")


def read_seeds(text: str) -> dict[str, str]:
    seeds: dict[str, str] = {}
    for raw in text.splitlines():
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        key, digest = raw.split()
        require(key in KILLS and key not in seeds, key, "unexpected or repeated seed")
        require(
            re.fullmatch("[0-9a-f]{64}", digest) is not None, key, "invalid seed hash"
        )
        seeds[key] = digest
    missing = sorted(KILLS - seeds.keys())
    require(not missing, ", ".join(missing), "missing seed")
    return seeds


def plant_missing_fallback(text: str) -> str:
    """Replace only the M2 part in a scratch copy, even after it has been measured."""
    row = text.index('[[gate]]\nid = "GATE-CORTEX-02"\n')
    end = text.index("\n[[gate]]\n", row)
    part = text.index('[[gate.part]]\nmilestone = "M2"\n', row, end)
    replacement = (
        '[[gate.part]]\nmilestone = "M2"\nstatus = "killed"\n'
        'measured = ""\nevidence = []\n'
        'recorded = { date = "", session = "", implemented_by = "" }\n'
    )
    return text[:part] + replacement + text[end:]


def decision_section(key: str, text: str, scope: str | None) -> str:
    """N40-03 step 6 puts all algorithms for one exit in the same document."""
    sections = re.split(r"(?m)^## Scope:[ \t]*(.+)$", text)
    if scope is None:
        require(len(sections) == 1, key, "unexpected ADR scope")
        return text
    matches = [
        body
        for heading, body in zip(sections[1::2], sections[2::2], strict=True)
        if heading.strip().strip("`") == scope
    ]
    require(len(matches) == 1, key, f"missing or repeated ADR scope {scope}")
    return matches[0]


def verify_adr(root: Path, row: dict, entry: dict) -> None:
    key = row["id"]
    outcome = entry["outcome"]
    require(outcome in OUTCOMES, key, "unknown outcome")
    milestone = entry.get("exit", row["decided"])
    reading = entry.get("reading")
    require(reading in (None, "final", "reopened"), key, "invalid reading")
    require(re.fullmatch("M[0-8]", milestone) is not None, key, "invalid milestone")
    suffix = f"-{reading}" if reading else ""
    adr = f"docs/adr/ADR-{key}-{milestone}{suffix}.md"
    require(entry["adr"] == adr, key, "non-canonical ADR")
    path = root / adr
    require(path.is_file(), key, f"missing {adr}")
    text = decision_section(key, path.read_text(encoding="utf-8"), entry.get("scope"))

    # Read the named fields of TEMPLATE-KILL-DECISION.md. A mention in the
    # alternatives or downstream changes does not state the decision.
    def field(label: str, problem: str) -> str:
        prefix = f"- **{label}:**"
        values = [
            line.strip().removeprefix(prefix).strip()
            for line in text.splitlines()
            if line.strip().startswith(prefix)
        ]
        require(len(values) == 1, key, problem)
        return values[0]

    actual = field("Outcome", "missing or repeated outcome")
    require(
        actual == f"`{outcome}`" or actual.startswith(f"`{outcome}` ("),
        key,
        "outcome disagrees with ADR",
    )
    session = entry["session"].strip()
    recorded = field("Recording session", "missing or repeated recording session")
    excluded = field("Implementer sessions excluded", "missing or repeated exclusions")
    excluded_ids = {session_id(s.strip().strip("`")) for s in excluded.split(",")}
    require(
        recorded == f"`{session}`" and session_id(session) not in excluded_ids,
        key,
        "invalid ADR recording session",
    )
    trigger = field("Trigger as registered", "trigger missing or repeated in ADR")
    require(trigger == f"`{row['trigger']}`", key, "trigger missing or changed in ADR")
    if outcome == "fired":
        fallback = entry.get("fallback_form", row["fallback"])
        require(
            isinstance(fallback, str)
            and bool(fallback.strip())
            and fallback in row["fallback"],
            key,
            "unknown fallback",
        )
        adopted = field(
            "Fallback in force (if `fired`)", "fallback missing or repeated in ADR"
        )
        require(adopted == f"`{fallback}`", key, "fallback missing or changed in ADR")
    else:
        require("fallback_form" not in entry, key, "fallback without a fired decision")
    # N40-03 allows decisions without a measurement to omit receipts entirely.
    receipts = entry.get("receipts", [])
    require(isinstance(receipts, list), key, "invalid receipt list")
    if outcome == "not-fired":
        require(bool(receipts), key, "no supporting receipt")
    for receipt in receipts:
        require(isinstance(receipt, str), key, "invalid receipt hash")
        digest = receipt.removeprefix("b3:")
        require(
            re.fullmatch("[0-9a-f]{64}", digest) is not None,
            key,
            "invalid receipt hash",
        )
        found = [
            root / "receipts" / kind / f"{digest}.json" for kind in ("pilots", "gates")
        ]
        require(
            any(p.is_file() and hash_hex(p.read_bytes()) == digest for p in found),
            key,
            "unresolved receipt",
        )
        require(
            re.search(rf"\b{digest}\b", text) is not None,
            key,
            "ADR does not cite its measurement",
        )


def inspect(
    root: Path, gates: list[dict], seeds: dict[str, str]
) -> dict[str, list[str]]:
    rows: dict[str, dict] = {}
    for row in gates:
        key = row["id"]
        require(key not in rows, key, "duplicate-id")
        rows[key] = row
    result: dict[str, list[str]] = {}
    for key, expected in seeds.items():
        require(
            key in rows and rows[key].get("kind") == "kill", key, "missing kill gate"
        )
        row = rows[key]
        payload = (
            f"frob.kill-seed/1\ntrigger={row['trigger']}\nfallback={row['fallback']}\n"
        )
        require(
            hash_hex(payload.encode()) == expected, key, "trigger or fallback changed"
        )
        parts = [
            part
            for name in row["reads"]
            if name.startswith("GATE-")
            for part in rows[name]["part"]
        ]
        implementers = {
            session_id(token)
            for part in parts
            for token in part.get("recorded", {}).get("implemented_by", "").split(",")
            if token.strip()
        }
        entries = row.get("decision", [])
        if isinstance(entries, dict):
            entries = [entries] if any(entries.values()) else []
        outcomes = []
        cited = set()
        for entry in entries:
            session = session_id(entry["session"])
            require(
                bool(session) and session not in implementers,
                key,
                "invalid recording session",
            )
            verify_adr(root, row, entry)
            cited.add(entry["adr"])
            outcomes.append(entry["outcome"])
        for path in sorted((root / "docs/adr").glob(f"ADR-{key}-M*.md")):
            require(
                path.relative_to(root).as_posix() in cited,
                key,
                "ADR without a decision",
            )
        result[key] = outcomes
    return result


def cortex_parts(rows: list[dict]) -> dict[str, list[str]]:
    """Report the observed parts without interpreting a pilot as a measurement."""
    observed = {}
    for row in rows:
        key = row["id"]
        if not key.startswith("GATE-CORTEX-"):
            continue
        require(key not in observed, key, "duplicate-id")
        require(bool(row.get("part")), key, "no milestone parts")
        observed[key] = [f"{p['milestone']}={p['status']}" for p in row["part"]]
    expected = {f"GATE-CORTEX-{n:02d}" for n in range(1, 23)}
    difference = expected.symmetric_difference(observed)
    require(not difference, ", ".join(sorted(difference)), "unexpected or missing gate")
    return observed


def main() -> int:
    try:
        if sys.argv[1:2] == ["--plant-killed"]:
            gates, dest = map(Path, sys.argv[2:])
            planted = plant_missing_fallback(gates.read_text(encoding="utf-8"))
            with dest.open("x", encoding="utf-8") as out:
                out.write(planted)
            return 0
        root, gates, ids = map(Path, sys.argv[1:])
        rows = tomllib.loads(gates.read_text(encoding="utf-8"))["gate"]
        seeds = read_seeds(ids.read_text(encoding="utf-8"))
        results = inspect(root, rows, seeds)
        parts = cortex_parts(rows)
    except (OSError, KeyError, TypeError, ValueError) as exc:
        print(f"Cortex decision check failed: {exc}", file=sys.stderr)
        return 1
    for key, readings in sorted(parts.items()):
        print(key, len(readings), ",".join(readings))
    for key, outcomes in results.items():
        print(key, len(outcomes), ",".join(outcomes) if outcomes else "not decided")
    return 0


if __name__ == "__main__":
    sys.exit(main())

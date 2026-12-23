"""Create only synthetic inputs for bet_register.sh. The Rust CLI decides the bets."""

from __future__ import annotations

import json
import sys
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "tools/oracle/design_canon"))
from blake3_ref import hash_hex


def canonical(obj: dict) -> bytes:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


def put(root: Path, obj: dict, *, change: bool = False) -> str:
    digest = hash_hex(canonical(obj))
    if change:
        obj["entries"][0]["measured"]["value"] = "0.78"
    data = canonical(obj)
    assert (hash_hex(data) != digest) == change
    with (root / "receipts/gates" / f"{digest}.json").open("xb") as out:
        out.write(data)
    return digest


def measure(name: str, value: str, unit: str, scope: str | None = None) -> dict:
    item = {"name": name, "value": value, "unit": unit}
    if scope is not None:
        item["class"] = scope
    return item


def receipt(root: Path, gate: str, controls: list[str], values: list[dict], change=False) -> str:
    entries = [
        {"id": f"ka:scratch-{i}", "measured": {**value, "threshold": "observed"},
         "outcome": "pass", "site": "host", "synthetic": True}
        for i, value in enumerate(values)
    ]
    return put(root, {
        "schema": "frob.gauntlet.receipt/1", "build_identity": "depgraph-receipt",
        "commit": "a" * 40, "dirty": False, "tier": "G1", "filter": "gate:" + gate,
        "controls": [{"gate": gate, "id": c, "outcome": "caught"} for c in controls],
        "counts": {"fail": 0, "obligations": 0, "pass": len(entries), "refused": 0, "skipped": 0},
        "entries": entries, "fingerprint": "synthetic-host", "gates": [{"id": gate, "line": "pass"}],
        "origin": ["synthetic"], "profile": "dev", "seed": 0, "session": "session:reviewer",
        "stack_dev": False, "stack_receipt": "sr:" + "b" * 64,
        "started": "2026-12-22T00:00:00Z", "toolchain": "scratch", "wall_ms": 1,
    }, change=change)


def tournament(root: Path, gate: str, milestone: str, strata: list[str]) -> str:
    classes = []
    for name in strata:
        quantities = []
        row = {"class": name, "fired_kill_gates": [], "quantities": quantities, "status": "pass"}
        if gate == "GATE-TENFOLD-13":
            value = "0.80" if name == "legged-biped" else "0.79"
            quantities.append(measure("incumbent_recovery_ratio", value, "ratio"))
        else:
            row["tenfold_verdict"] = "measured"
            if gate == "GATE-TENFOLD-06":
                quantities.append(measure("composed_incumbent_time_ratio", "2", "ratio"))
            quantities.append(measure("tenfold_ratio", "6", "ratio"))
        classes.append(row)
    digest = put(root, {
        "classes": classes, "gate": gate, "milestone": milestone,
        "report_digest": "blake3:" + "c" * 64, "schema": "frob.bet-observations/1",
    })
    return "blake3:" + digest


def tournament_register(root: Path, live: str, bets: str, rows: dict, plant: str) -> str:
    strata = rows["BET-13"]["classes"]
    assert strata == rows["BET-14"]["classes"] and len(set(strata)) == len(strata) == 11
    assert "legged-quad" in strata and "legged-biped" in strata
    if plant == "legged-quadruped":
        bets = bets.replace('"legged-quad"', '"legged-quadruped"', 1)
    elif plant == "nondeciding-source":
        bets = bets.replace('source = "GATE-CORTEX-12"', 'source = "GATE-CORTEX-21"', 1)
    elif plant == "missing-m7-clause":
        start = bets.index('[[bet.falsifier]]\nid = "b"\nscope = "bet"', bets.index('id = "BET-13"'))
        end = bets.index('[[bet]]\nid = "BET-14"', start)
        bets = bets[:start] + bets[end:]
    (root / "bets.toml").write_text(bets, encoding="utf-8")

    rank = {"quadruped": ("7", "0"), "biped": ("8", "0"), "humanoid": ("8", "1")}
    records = {
        "GATE-TENFOLD-06": ("M3", [measure("matched_reducer_cost_ratio", "1", "ratio")]),
        "GATE-TENFOLD-07": ("M7", []),
        "GATE-TENFOLD-13": ("M7", []),
        "GATE-REFLEX-04": ("M4", [measure("result", "1", "flag")]),
        "GATE-ATEL-07": ("M4", [measure("kendall_tau_lower_bound", "0.91", "tau", c) for c in rank]),
        "GATE-CORTEX-12": ("M4", [
            m for c, (n, winner) in rank.items() for m in (
                measure("top10_survivor_count", n, "designs", c),
                measure("winner_discarded_count", winner, "count", c),
            )
        ]),
        "GATE-CORTEX-21": ("M3", [measure("result", "1", "flag")]),
    }
    blocks = live.split("[[gate]]")
    for i, block in enumerate(blocks):
        gate = block.strip().splitlines()[0].removeprefix('id = "').removesuffix('"')
        if gate not in records:
            continue
        ms, values = records.pop(gate)
        header, *parts = block.split("[[gate.part]]")
        header = header.replace("controls = []", 'controls = ["NC-0001"]', 1)
        controls = tomllib.loads(header)["controls"]
        index, = [j for j, p in enumerate(parts) if p.startswith(f'\nmilestone = "{ms}"\n')]
        measured = "scratch receipt [synthetic]"
        if gate.startswith("GATE-TENFOLD-"):
            token = tournament(root, gate, ms, strata)
            measured += " report=" + token
            values.append(measure("report_digest", token, "blake3"))
        digest = receipt(root, gate, controls, values)
        before = 'status = "not-run"\nmeasured = ""'
        assert before in parts[index], gate
        parts[index] = parts[index].replace(
            before, f'status = "pass"\nmeasured = "{measured}"\nreceipt = "{digest}"', 1
        )
        blocks[i] = "[[gate.part]]".join([header, *parts])
    assert not records, records
    return "[[gate]]".join(blocks)


def one_gate(root: Path, case: str, rows: dict, plant: str) -> str:
    held = case == "held"
    bet = "BET-09" if held else "BET-06"
    clause, = rows[bet]["falsifier"]
    gate = clause["source"]
    ms = "M2" if held else "M3"
    controls = (["NC-0418"] if plant != "pass-without-control" else []) if held else ["NC-2598"]
    name = "unrelated_fraction" if case == "missing-quantity" else clause["quantity"]
    value = measure(name, "0.38" if held else "0.79", clause["unit"], None if held else "quadruped")
    digest = receipt(root, gate, controls, [value], change=case == "changed-receipt")
    data = (root / "receipts/gates" / f"{digest}.json").read_bytes()
    actual = json.loads(data)["entries"][0]["measured"]
    print("synthetic", case, "bet=" + bet, "class=" + actual.get("class", "aggregate"),
          "clause=" + clause["id"], "quantity=" + clause["quantity"],
          "value=" + (actual["value"] if actual["name"] == clause["quantity"] else "absent"),
          "unit=" + actual["unit"], "threshold=" + clause["threshold"], "source=" + gate,
          "receipt=blake3:" + digest, "file=blake3:" + hash_hex(data))
    return f"""schema = "frob.gates/1"
[[gate]]
id = "{gate}"
kind = "convergence"
claim = "{"performance" if held else "design-comparison"}"
claim_id = "{gate}"
section = "4"
threshold = "{clause["comparator"]} {clause["threshold"]}"
milestone = "{ms}"
tier = ["G1:host"]
controls = {json.dumps(controls)}
[[gate.part]]
milestone = "{ms}"
status = "pass"
measured = "scratch receipt [synthetic]"
receipt = "{digest}"
evidence = ["{digest}"]
recorded = {{ date = "2026-12-22", session = "session:reviewer", implemented_by = "session:builder" }}
"""


def main() -> None:
    root = Path(sys.argv[1])
    case, plant = sys.argv[2:]
    if case not in {"recorded", "missing-quantity", "changed-receipt", "held", "tournament"}:
        raise ValueError(case)
    root.mkdir()
    (root / "receipts/gates").mkdir(parents=True)
    (root / "registries").mkdir()
    bets = (REPO / "crates/frob-conformance/registry/bets.toml").read_text(encoding="utf-8")
    rows = {b["id"]: b for b in tomllib.loads(bets)["bet"]}
    if case == "tournament":
        live = (REPO / "registries/gates.toml").read_text(encoding="utf-8")
        gates = tournament_register(root, live, bets, rows, plant)
    else:
        gates = one_gate(root, case, rows, plant)
    tomllib.loads(gates)
    (root / "registries/gates.toml").write_text(gates, encoding="utf-8")


if __name__ == "__main__":
    main()

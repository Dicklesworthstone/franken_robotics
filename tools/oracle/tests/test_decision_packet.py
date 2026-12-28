#!/usr/bin/env python3
"""Unit & adversarial negative-control tests for tools/oracle/decision_packet.py (RCB-02)."""

from __future__ import annotations

import json
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ORACLE_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = ORACLE_DIR.parents[1]
if str(ORACLE_DIR) not in sys.path:
    sys.path.insert(0, str(ORACLE_DIR))

from decision_packet import (  # noqa: E402
    BeadNode,
    C14_EXPECTED_ORDER,
    CycleError,
    SCHEMA_ID,
    audit_compute_envelope_and_c14,
    build_adjacency,
    bv_fallback_packet,
    celf_submodular_select,
    compile_decision_packet_from_graph,
    kahn_toposort,
    lengauer_tarjan_dominators,
)


def _naive_dominators(nodes, edges, root):
    adj = build_adjacency(nodes, edges)

    def reach(a, s):
        vis = set()
        stk = [s]
        while stk:
            u = stk.pop()
            if u in vis:
                continue
            vis.add(u)
            for v in a.get(u, ()):
                if v not in vis:
                    stk.append(v)
        return vis

    base = reach(adj, root)
    dom_sets = {v: set() for v in base}
    for cand in base:
        if cand == root:
            for v in base:
                dom_sets[v].add(root)
            continue
        r_nodes = [n for n in base if n != cand]
        r_edges = [(u, v) for u, v in edges if u != cand and v != cand]
        without = reach(build_adjacency(r_nodes, r_edges), root)
        for v in base:
            if v not in without:
                dom_sets[v].add(cand)
    idom = {root: root}
    for v in base:
        if v == root:
            continue
        strict = dom_sets[v] - {v}
        for d in strict:
            if strict.issubset(dom_sets[d]):
                idom[v] = d
                break
    return idom


def _write_db(db_path: Path, beads, edges) -> None:
    conn = sqlite3.connect(str(db_path))
    conn.executescript(
        """
        CREATE TABLE issues (id TEXT PRIMARY KEY, title TEXT, status TEXT, priority INTEGER, issue_type TEXT, description TEXT);
        CREATE TABLE labels (issue_id TEXT, label TEXT);
        CREATE TABLE dependencies (issue_id TEXT, depends_on_id TEXT, type TEXT);
        """
    )
    for b in beads:
        conn.execute(
            "INSERT INTO issues VALUES (?, ?, ?, ?, ?, ?)",
            (b.id, b.title, b.status, b.priority, b.issue_type, b.description),
        )
        for lbl in b.labels:
            conn.execute("INSERT INTO labels VALUES (?, ?)", (b.id, lbl))
    for blk, tgt in edges:
        conn.execute("INSERT INTO dependencies VALUES (?, ?, 'blocks')", (tgt, blk))
    conn.commit()
    conn.close()


class DecisionPacketUnitTests(unittest.TestCase):
    def test_kahn_deterministic_and_cycle_negative_control(self) -> None:
        order = kahn_toposort(["c", "a", "b"], [("a", "b"), ("b", "c")])
        self.assertEqual(order, ["a", "b", "c"])
        with self.assertRaises(CycleError) as ctx:
            kahn_toposort(["x", "y", "z"], [("x", "y"), ("y", "z"), ("z", "x")])
        self.assertEqual(ctx.exception.cycle[0], ctx.exception.cycle[-1])
        self.assertIn("y", ctx.exception.cycle)

    def test_lengauer_tarjan_matches_brute_force_oracle(self) -> None:
        nodes = ["R", "A", "B", "C", "D", "E", "F"]
        edges = [("R", "A"), ("R", "B"), ("A", "C"), ("B", "C"), ("C", "D"), ("C", "E"), ("D", "F"), ("E", "F"), ("B", "E")]
        self.assertEqual(lengauer_tarjan_dominators(nodes, edges, "R"), _naive_dominators(nodes, edges, "R"))

    def test_celf_beats_naive_degree_on_overlapping_decisions(self) -> None:
        weights = {f"u{i}": 10.0 for i in range(1, 6)}
        weights["u6"] = 1.0
        for i in range(1, 5):
            weights[f"v{i}"] = 10.0
        cov = {
            "DEC-A": {"u1", "u2", "u3", "u4", "u5"},
            "DEC-B": {"u1", "u2", "u3", "u4", "u5", "u6"},
            "DEC-C": {"v1", "v2", "v3", "v4"},
        }
        selected, total_u, _ = celf_submodular_select(["DEC-A", "DEC-B", "DEC-C"], cov, weights, 2)
        self.assertEqual([c for c, _, _ in selected], ["DEC-B", "DEC-C"])
        self.assertAlmostEqual(total_u, 91.0)

    def test_kitchen_decoy_decisions_quarantined_zero_weight(self) -> None:
        """Planted Negative Control: 500 Kitchen decoy beads & Kitchen decisions vs 2 M0 decisions."""
        beads = {
            "frob-bd-044": BeadNode("frob-bd-044", "[BD-044] M0 exit", "open", 0, "task", "", ("m0",)),
            "frob-n37-31": BeadNode("frob-n37-31", "[N37-31] decision: admit cap-std", "open", 0, "task", "", ("m0", "owner-decision")),
            "frob-n13-09": BeadNode("frob-n13-09", "[N13-09] Decision OPEN-MARROW-1", "open", 0, "task", "", ("m0", "owner-decision")),
        }
        edges = [("frob-n37-31", "frob-bd-044"), ("frob-n13-09", "frob-bd-044")]
        for k in range(1, 11):
            dk = f"frob-kitchen-dec-{k:03d}"
            beads[dk] = BeadNode(dk, f"[KITCH-DEC-{k:03d}] Decision kitchen pasta camera {k}", "open", 0, "task", "", ("kitchen", "owner-decision"))
            for j in range(1, 51):
                lk = f"frob-kitchen-leaf-{k:03d}-{j:03d}"
                beads[lk] = BeadNode(lk, f"Kitchen steering polish {k}-{j}", "open", 0, "task", "", ("kitchen",))
                edges.append((dk, lk))

        out = compile_decision_packet_from_graph(beads, edges, top_k=5)
        self.assertEqual(out["schema"], SCHEMA_ID)
        self.assertGreaterEqual(out["quarantined_kitchen_count"], 500)
        got_ids = {row["id"] for row in out["celf_batch"]}
        self.assertEqual(got_ids, {"frob-n37-31", "frob-n13-09"})
        for row in out["celf_batch"]:
            self.assertNotIn("kitchen", row["id"])

    def test_live_compute_envelope_and_c14_precedence_audit(self) -> None:
        audit = audit_compute_envelope_and_c14(REPO_ROOT)
        self.assertTrue(audit["ok"], f"C14/envelope audit findings: {audit['findings']}")
        self.assertEqual(audit["schema"], "frob.compute_envelope/1")
        self.assertEqual(audit["in_force"], "E0")
        self.assertEqual(tuple(audit["c14_precedence_order"]), C14_EXPECTED_ORDER)
        self.assertEqual(tuple(audit["c14_codes_present"]), C14_EXPECTED_ORDER)

    def test_cli_cycle_aborts_exit_2_and_bv_fallback_schema(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            db = Path(tmp) / "cyc.db"
            b1 = BeadNode("frob-d1", "[N37-31] Decision A", "open", 0, "task", "", ("owner-decision",))
            b2 = BeadNode("frob-d2", "[N13-09] Decision B", "open", 0, "task", "", ("owner-decision",))
            _write_db(db, [b1, b2], [("frob-d1", "frob-d2"), ("frob-d2", "frob-d1")])
            res = subprocess.run(
                [sys.executable, str(ORACLE_DIR / "decision_packet.py"), "--db", str(db), "--json"],
                capture_output=True,
                text=True,
                timeout=30,
                check=False,
            )
            self.assertEqual(res.returncode, 2)
            try:
                err = json.loads(res.stderr)
            except json.JSONDecodeError as exc:
                self.fail(f"expected JSON cycle error on stderr: {exc}")
            self.assertEqual(err["error"], "cycle-detected")

        fake_bv = json.dumps(
            {
                "triage": {
                    "recommendations": [
                        {"id": "frob-n37-31-mrz1", "title": "[N37-31] decision", "priority": 0, "score": 0.9, "unblocks_count": 2387},
                        {"id": "frob-n13-09-abc2", "title": "[N13-09] decision", "priority": 0, "score": 0.8, "unblocks_count": 2100},
                    ]
                }
            }
        )
        fake_proc = subprocess.CompletedProcess(args=["bv", "--robot-triage"], returncode=0, stdout=fake_bv, stderr="")
        with patch("decision_packet.subprocess.run", return_value=fake_proc):
            fb = bv_fallback_packet(REPO_ROOT, 5)
            fb_zero = bv_fallback_packet(REPO_ROOT, 0)
            fb_neg = bv_fallback_packet(REPO_ROOT, -1)
        self.assertEqual(fb["schema"], SCHEMA_ID)
        self.assertEqual(fb["compiler_mode"], "bv-fallback")
        self.assertEqual(len(fb["celf_batch"]), 2)
        self.assertEqual(fb_zero["celf_batch"], [])
        self.assertEqual(fb_neg["celf_batch"], [])

    def test_celf_tie_breaking_skips_stale_lex_later_reeval(self) -> None:
        # After B covers {v, w}, C's stale gain 20 decays to 10 (tying A) while Z stays stale at 10.
        # Heap key (-gain, cid, evaluated_at) selects A cleanly without re-evaluating stale Z.
        weights = {"u": 10.0, "v": 10.0, "w": 10.0, "x": 10.0}
        cov = {
            "A": {"u"},
            "B": {"v", "w"},
            "C": {"u", "v"},
            "Z": {"x"},
        }
        selected, total_u, _ = celf_submodular_select(["A", "B", "C", "Z"], cov, weights, 3)
        self.assertEqual([c for c, _, _ in selected], ["B", "A", "Z"])
        self.assertAlmostEqual(total_u, 40.0)

    def test_kahn_iterator_edges_open_db_close_bv_cum_utility_and_repo_root_default_db(self) -> None:
        from decision_packet import open_readonly_db

        # 1. Exhaustible iterator passed to kahn_toposort must still detect cycles and enforce order.
        with self.assertRaises(CycleError):
            kahn_toposort(["a", "b"], iter([("a", "b"), ("b", "a")]))
        self.assertEqual(kahn_toposort(["b", "a"], iter([("a", "b")])), ["a", "b"])

        # 2. open_readonly_db closes connections on OperationalError retries and fatal errors.
        closed_count = 0

        class FakeConn:
            def __init__(self) -> None:
                self.row_factory = None
                self.closed = False

            def execute(self, _sql: str):
                raise sqlite3.OperationalError("database is locked")

            def close(self) -> None:
                nonlocal closed_count
                self.closed = True
                closed_count += 1

        opened = 0

        def fake_connect(*_a, **_kw):
            nonlocal opened
            opened += 1
            return FakeConn()

        with (
            patch("decision_packet.sqlite3.connect", side_effect=fake_connect),
            patch("decision_packet.time.sleep", return_value=None),
        ):
            with self.assertRaises(sqlite3.OperationalError):
                open_readonly_db(Path("/tmp/nonexistent-locked.db"), max_wait_s=0.01)
        self.assertGreaterEqual(opened, 1)
        self.assertEqual(closed_count, opened)

        # 3. bv_fallback_packet accumulates cumulative_utility and celf_total_utility.
        fake_bv = json.dumps(
            {
                "triage": {
                    "recommendations": [
                        {"id": "frob-d1", "title": "[N37-31] decision", "priority": 0, "score": 0.9, "unblocks_count": 10},
                        {"id": "frob-d2", "title": "[N13-09] decision", "priority": 0, "score": 0.8, "unblocks_count": 5},
                    ]
                }
            }
        )
        fake_proc = subprocess.CompletedProcess(args=["bv", "--robot-triage"], returncode=0, stdout=fake_bv, stderr="")
        with patch("decision_packet.subprocess.run", return_value=fake_proc):
            fb = bv_fallback_packet(REPO_ROOT, 5)
        self.assertAlmostEqual(fb["celf_batch"][0]["cumulative_utility"], 0.9, places=6)
        self.assertAlmostEqual(fb["celf_batch"][1]["cumulative_utility"], 1.7, places=6)
        self.assertAlmostEqual(fb["celf_total_utility"], 1.7, places=6)

        # 4. --repo-root resolves default --db relative to repo_root regardless of CWD.
        with tempfile.TemporaryDirectory() as tmp:
            fake_repo = Path(tmp) / "repo"
            (fake_repo / ".beads").mkdir(parents=True)
            b1 = BeadNode("frob-bd-044", "[BD-044] M0 exit", "open", 0, "task", "", ("m0",))
            b2 = BeadNode("frob-n37-31", "[N37-31] Decision A", "open", 0, "task", "", ("m0", "owner-decision"))
            _write_db(fake_repo / ".beads/beads.db", [b1, b2], [("frob-n37-31", "frob-bd-044")])
            res = subprocess.run(
                [sys.executable, str(ORACLE_DIR / "decision_packet.py"), "--repo-root", str(fake_repo), "--json"],
                cwd=tmp,
                capture_output=True,
                text=True,
                timeout=30,
                check=False,
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            parsed = json.loads(res.stdout)
            self.assertEqual([r["id"] for r in parsed["celf_batch"]], ["frob-n37-31"])

    def test_envelope_and_c14_audit_negative_controls(self) -> None:
        base_env = (
            'schema = "frob.compute_envelope/1"\n'
            'in_force = "E0"\n'
            '[class.E0]\nstate = "approved"\n'
            '[class.E3]\nstate = "proposed"\n'
        )
        valid_ref = (
            '[[refusal]]\ncode = "FROB-REF-701"\n'
            '[[refusal]]\ncode = "FROB-REF-704"\nrelated = ["FROB-REF-761"]\n'
            '[[refusal]]\ncode = "FROB-REF-761"\n'
        )
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            reg = root / "registries"
            reg.mkdir()

            # 1. Missing [[refusal]] FROB-REF-761 even when mentioned in related=[] must fail.
            (reg / "compute_envelope.toml").write_text(base_env, encoding="utf-8")
            (reg / "refusals.toml").write_text(
                '[[refusal]]\ncode = "FROB-REF-701"\n'
                '[[refusal]]\ncode = "FROB-REF-704"\nrelated = ["FROB-REF-761"]\n',
                encoding="utf-8",
            )
            a1 = audit_compute_envelope_and_c14(root)
            self.assertFalse(a1["ok"])
            self.assertTrue(any("FROB-REF-761" in f for f in a1["findings"]), a1["findings"])

            # 2. status="amended" with empty approved_by must fail.
            (reg / "refusals.toml").write_text(valid_ref, encoding="utf-8")
            (reg / "compute_envelope.toml").write_text(
                base_env
                + '[[request]]\nid = "R15"\nclass = "E1"\nstatus = "amended"\n'
                'approved_by = ""\nnot_approved_fallback = "hold"\n',
                encoding="utf-8",
            )
            a2 = audit_compute_envelope_and_c14(root)
            self.assertFalse(a2["ok"])
            self.assertTrue(any("amended without approved_by" in f for f in a2["findings"]), a2["findings"])

            # 3. in_force="E3" while [class.E3] is proposed must fail.
            (reg / "compute_envelope.toml").write_text(
                base_env.replace('in_force = "E0"', 'in_force = "E3"'),
                encoding="utf-8",
            )
            a3 = audit_compute_envelope_and_c14(root)
            self.assertFalse(a3["ok"])
            self.assertTrue(any("is not approved" in f for f in a3["findings"]), a3["findings"])


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""Unit & adversarial negative-control tests for dag_math.py and swarm_frontier.py (RCB-10)."""

from __future__ import annotations

import json
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

LIB_DIR = Path(__file__).resolve().parents[1]
if str(LIB_DIR) not in sys.path:
    sys.path.insert(0, str(LIB_DIR))

from dag_math import (  # noqa: E402
    CycleError,
    build_adjacency,
    celf_submodular_select,
    dominator_chain,
    greedy_lock_disjoint_assign,
    kahn_toposort,
    lengauer_tarjan_dominators,
    reachable_from,
)
from swarm_frontier import (  # noqa: E402
    BeadRecord,
    SCHEMA_ID,
    compute_frontier_from_graph,
)


def _naive_dominators(nodes, edges, root):
    """Brute-force O(V*(V+E)) dominator oracle via node deletion for verification."""
    adj = build_adjacency(nodes, edges)
    base_reach = reachable_from(adj, root)
    dom_sets = {v: set() for v in base_reach}
    for cand in base_reach:
        if cand == root:
            for v in base_reach:
                dom_sets[v].add(root)
            continue
        reduced_nodes = [n for n in base_reach if n != cand]
        reduced_edges = [(u, v) for u, v in edges if u != cand and v != cand]
        r_adj = build_adjacency(reduced_nodes, reduced_edges)
        without = reachable_from(r_adj, root)
        for v in base_reach:
            if v not in without:
                dom_sets[v].add(cand)
    idom = {root: root}
    for v in base_reach:
        if v == root:
            continue
        strict = dom_sets[v] - {v}
        # Immediate dominator is the unique strict dominator dominated by all other strict dominators.
        for d in strict:
            if strict.issubset(dom_sets[d]):
                idom[v] = d
                break
    return idom


def _create_test_db(db_path: Path, beads, edges) -> None:
    conn = sqlite3.connect(str(db_path))
    conn.executescript(
        """
        CREATE TABLE issues (
            id TEXT PRIMARY KEY,
            title TEXT,
            status TEXT,
            priority INTEGER,
            issue_type TEXT,
            assignee TEXT,
            description TEXT
        );
        CREATE TABLE labels (issue_id TEXT, label TEXT);
        CREATE TABLE dependencies (issue_id TEXT, depends_on_id TEXT, type TEXT);
        CREATE TABLE comments (id INTEGER PRIMARY KEY AUTOINCREMENT, issue_id TEXT, author TEXT, text TEXT);
        """
    )
    for b in beads:
        conn.execute(
            "INSERT INTO issues VALUES (?, ?, ?, ?, ?, ?, ?)",
            (b.id, b.title, b.status, b.priority, b.issue_type, b.assignee, b.description),
        )
        for lbl in b.labels:
            conn.execute("INSERT INTO labels VALUES (?, ?)", (b.id, lbl))
    for blocker, blocked in edges:
        conn.execute(
            "INSERT INTO dependencies VALUES (?, ?, 'blocks')",
            (blocked, blocker),
        )
    conn.commit()
    conn.close()


class DagMathTests(unittest.TestCase):
    def test_kahn_toposort_deterministic_and_valid(self) -> None:
        nodes = ["d", "b", "c", "a"]
        edges = [("a", "b"), ("a", "c"), ("b", "d"), ("c", "d")]
        order = kahn_toposort(nodes, edges)
        self.assertEqual(order, ["a", "b", "c", "d"])

    def test_kahn_cycle_negative_control(self) -> None:
        nodes = ["n1", "n2", "n3", "n4"]
        edges = [("n1", "n2"), ("n2", "n3"), ("n3", "n2"), ("n3", "n4")]
        with self.assertRaises(CycleError) as ctx:
            kahn_toposort(nodes, edges)
        cyc = ctx.exception.cycle
        self.assertEqual(cyc[0], cyc[-1])
        self.assertIn("n2", cyc)
        self.assertIn("n3", cyc)

    def test_lengauer_tarjan_matches_brute_force_oracle(self) -> None:
        # Classic non-trivial CFG with cross edges, bypasses, and articulation points.
        nodes = ["R", "A", "B", "C", "D", "E", "F", "G", "H", "I"]
        edges = [
            ("R", "A"),
            ("R", "B"),
            ("A", "C"),
            ("B", "C"),
            ("C", "D"),
            ("C", "E"),
            ("D", "F"),
            ("E", "F"),
            ("F", "G"),
            ("G", "H"),
            ("F", "H"),
            ("H", "I"),
            ("B", "E"),
        ]
        lt = lengauer_tarjan_dominators(nodes, edges, "R")
        brute = _naive_dominators(nodes, edges, "R")
        self.assertEqual(lt, brute)
        self.assertEqual(dominator_chain(lt, "I"), ["R", "F", "H", "I"])

    def test_celf_beats_naive_degree_on_overlapping_cones(self) -> None:
        # Candidate A covers {u1..u5} (weight 50), B covers {u1..u5, u6} (weight 51),
        # C covers {v1..v4} (weight 40, disjoint!).
        # Naive top-2 picks (B, A) -> utility 51; CELF picks (B, C) -> utility 91!
        weights = {f"u{i}": 10.0 for i in range(1, 6)}
        weights["u6"] = 1.0
        for i in range(1, 5):
            weights[f"v{i}"] = 10.0
        cov = {
            "A": {"u1", "u2", "u3", "u4", "u5"},
            "B": {"u1", "u2", "u3", "u4", "u5", "u6"},
            "C": {"v1", "v2", "v3", "v4"},
        }
        selected, total_u, _ = celf_submodular_select(["A", "B", "C"], cov, weights, 2)
        self.assertEqual([c for c, _, _ in selected], ["B", "C"])
        self.assertAlmostEqual(total_u, 91.0)

    def test_celf_tie_breaking_matches_naive_greedy_oracle(self) -> None:
        # Stale-to-tied trap: after B covers {v, w}, C's stale gain 20 drops to 10,
        # tying fresh A (gain 10). Deterministic tie-breaking must select A before C.
        weights = {"u": 10.0, "v": 10.0, "w": 10.0}
        cov = {
            "A": {"u"},
            "B": {"v", "w"},
            "C": {"u", "v"},
        }
        selected, total_u, _ = celf_submodular_select(["A", "B", "C"], cov, weights, 3)
        self.assertEqual([c for c, _, _ in selected], ["B", "A", "C"])
        self.assertAlmostEqual(total_u, 30.0)

        # Cross-check against brute-force naive greedy across 40 seeded tie-heavy graphs.
        import random

        rng = random.Random(20261225)
        universe = [f"e{i}" for i in range(10)]
        for _ in range(40):
            w = {u: float(rng.choice([1, 2, 2, 5])) for u in universe}
            cands = [f"c{i}" for i in range(8)]
            c_sets = {
                c: {u for u in universe if rng.random() < 0.35}
                for c in cands
            }
            celf_sel, celf_util, _ = celf_submodular_select(cands, c_sets, w, 6)

            # Naive greedy with (-marginal_gain, candidate_id) tie-breaking.
            remaining = sorted(cands)
            covered = set()
            naive_sel = []
            naive_util = 0.0
            for _step in range(6):
                best = min(
                    remaining,
                    key=lambda cid: (
                        -sum(w[u] for u in c_sets[cid] if u not in covered),
                        cid,
                    ),
                )
                gain = sum(w[u] for u in c_sets[best] if u not in covered)
                naive_util += gain
                naive_sel.append((best, gain, naive_util))
                covered.update(c_sets[best])
                remaining.remove(best)

            self.assertEqual([x[0] for x in celf_sel], [x[0] for x in naive_sel])
            self.assertAlmostEqual(celf_util, naive_util)

    def test_lock_disjoint_assignment(self) -> None:
        ranked = ["b1", "b2", "b3", "b4"]
        locks = {
            "b1": {"frob-core"},
            "b2": {"frob-core", "frob-cli"},
            "b3": {"frob-fsim"},
            "b4": {"frob-cli"},
        }
        assigned, skipped = greedy_lock_disjoint_assign(ranked, locks, 3)
        self.assertEqual(assigned, ["b1", "b3", "b4"])
        self.assertEqual(skipped, [("b2", ["frob-core"])])


class SwarmFrontierAdversarialTests(unittest.TestCase):
    def test_500_kitchen_decoy_negative_control(self) -> None:
        """Planted Negative Control: 500 high-fanout Kitchen decoys vs 3 genuine M0 dominators."""
        beads = {}
        edges = []

        # M0 sink BD-044 dominated by 3 genuine M0 spine roots m0_dom_1..3
        beads["frob-bd-044"] = BeadRecord(
            "frob-bd-044", "[BD-044] M0 exit review", "open", 0, "task", "", "M0 exit", ("m0", "m0-exit"), 0
        )
        for i in range(1, 4):
            bid = f"frob-bd-00{i}"
            beads[bid] = BeadRecord(
                bid,
                f"[BD-00{i}] Core M0 spine crate {i}",
                "open",
                0,
                "task",
                "",
                f"crates/frob-spine-{i}/src/lib.rs",
                ("m0", "solid", "review-notes-open"),
                1,
            )
            # Each M0 dominator unlocks a small M0 chain into BD-044
            mid = f"frob-bd-01{i}"
            beads[mid] = BeadRecord(
                mid,
                f"[BD-01{i}] M0 integration step {i}",
                "open",
                1,
                "task",
                "",
                f"crates/frob-mid-{i}/src/lib.rs",
                ("m0", "solid"),
                0,
            )
            edges.append((bid, mid))
            edges.append((mid, "frob-bd-044"))

        # Plant 500 high-fanout Kitchen decoy beads (each unblocking 100 downstream kitchen polish tasks!)
        for k in range(1, 11):
            root_k = f"frob-kitchen-root-{k:03d}"
            beads[root_k] = BeadRecord(
                root_k,
                f"[KITCH-{k:03d}] Commissary kitchen pasta camera polish {k}",
                "open",
                0,
                "task",
                "",
                "tools/kitchen_demo/cam.ts",
                ("kitchen", "kitchen-realism", "review-notes-open"),
                1,
            )
            for j in range(1, 50):
                leaf_k = f"frob-kitchen-leaf-{k:03d}-{j:03d}"
                beads[leaf_k] = BeadRecord(
                    leaf_k,
                    f"Kitchen badas steering polish {k}-{j}",
                    "open",
                    0,
                    "task",
                    "",
                    "web/src/kitchen/scene.ts",
                    ("kitchen",),
                    0,
                )
                edges.append((root_k, leaf_k))

        # Verify >500 Kitchen decoys planted.
        self.assertGreaterEqual(len(beads) - 7, 500)

        out = compute_frontier_from_graph(
            beads, edges, n_agents=3, top_review_notes=10, m0_sink_token="BD-044"
        )
        self.assertEqual(out["schema"], SCHEMA_ID)
        self.assertGreaterEqual(out["quarantined_kitchen_count"], 500)
        assigned_ids = [a["id"] for a in out["agent_assignments"]]
        self.assertEqual(set(assigned_ids), {"frob-bd-001", "frob-bd-002", "frob-bd-003"})
        # Zero Kitchen decoys in top assignments or review-notes triage!
        for a in out["agent_assignments"]:
            self.assertNotIn("kitchen", a["id"])
        for rn in out["review_notes_top_k"]:
            self.assertNotIn("kitchen", rn["id"])

    def test_cli_cycle_exits_nonzero_with_exact_cycle(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            db = Path(tmp) / "cycle.db"
            b1 = BeadRecord("frob-cyc-a", "[BD-001] A", "open", 0, "task", "", "", ("m0",), 0)
            b2 = BeadRecord("frob-cyc-b", "[BD-002] B", "open", 0, "task", "", "", ("m0",), 0)
            _create_test_db(db, [b1, b2], [("frob-cyc-a", "frob-cyc-b"), ("frob-cyc-b", "frob-cyc-a")])
            res = subprocess.run(
                [sys.executable, str(LIB_DIR / "swarm_frontier.py"), "--db", str(db), "--json"],
                capture_output=True,
                text=True,
                timeout=30,
                check=False,
            )
            self.assertEqual(res.returncode, 2)
            try:
                payload = json.loads(res.stderr)
            except json.JSONDecodeError as exc:
                self.fail(f"expected JSON cycle error on stderr: {exc}")
            self.assertEqual(payload["error"], "cycle-detected")
            self.assertIn("frob-cyc-a", payload["cycle"])
            self.assertIn("frob-cyc-b", payload["cycle"])

    def test_deferred_m2_m8_registries_quarantined_even_if_mislabeled_m1(self) -> None:
        """Planted Negative Control: 50 deferred M2-M8 registries (even stamped m1) get w_prod=0."""
        beads = {
            "frob-bd-044": BeadRecord(
                "frob-bd-044", "[BD-044] M0 exit", "open", 0, "task", "", "M0 exit", ("m0", "m0-exit"), 0
            ),
            "frob-bd-001": BeadRecord(
                "frob-bd-001", "[BD-001] Core crate", "open", 0, "task", "", "crates/frob-core/src/lib.rs", ("m0",), 0
            ),
        }
        edges = [("frob-bd-001", "frob-bd-044")]
        for i in range(1, 51):
            rid = f"frob-n25-ka-{i:03d}"
            beads[rid] = BeadRecord(
                rid,
                f"[N25-KA] Augur registry chunk {i}",
                "open",
                0,
                "task",
                "",
                "crates/frob-conformance/registry/known_answers.toml",
                ("augur", "m1", "registry", "test"),
                0,
            )
            # Give each deferred registry a fanout leaf so unweighted triage would prefer it.
            leaf = f"frob-n25-leaf-{i:03d}"
            beads[leaf] = BeadRecord(
                leaf, f"[N25-CX] Augur cx {i}", "open", 0, "task", "", "controls.toml", ("augur", "m1", "registry"), 0
            )
            edges.append((rid, leaf))

        out = compute_frontier_from_graph(beads, edges, n_agents=4, m0_sink_token="BD-044")
        self.assertEqual(out["deferred_registry_count"], 100)
        self.assertEqual([a["id"] for a in out["agent_assignments"]], ["frob-bd-001"])

    def test_bv_fallback_schema_and_mode(self) -> None:
        """Verify fallback path returns valid frob.swarm-frontier/1 with scheduler_mode=bv-fallback."""
        from unittest.mock import patch
        from swarm_frontier import bv_fallback_frontier

        fake_bv = json.dumps(
            {
                "triage": {
                    "recommendations": [
                        {"id": "frob-bd-006", "title": "[BD-006] FSim", "priority": 0, "score": 0.99, "unblocks_count": 50}
                    ]
                }
            }
        )
        fake_proc = subprocess.CompletedProcess(args=["bv", "--robot-triage"], returncode=0, stdout=fake_bv, stderr="")
        with patch("swarm_frontier.subprocess.run", return_value=fake_proc):
            out = bv_fallback_frontier(Path.cwd(), 3)
        self.assertEqual(out["schema"], SCHEMA_ID)
        self.assertEqual(out["scheduler_mode"], "bv-fallback")
        self.assertEqual(len(out["agent_assignments"]), 1)
        self.assertEqual(out["agent_assignments"][0]["id"], "frob-bd-006")

    def test_bv_fallback_clamps_nonpositive_n_agents(self) -> None:
        """Negative or zero n_agents must yield zero assignments, never recs[:-1]."""
        from unittest.mock import patch
        from swarm_frontier import bv_fallback_frontier

        fake_bv = json.dumps(
            {
                "triage": {
                    "recommendations": [
                        {"id": "frob-a", "title": "A", "priority": 0, "score": 0.9, "unblocks_count": 3},
                        {"id": "frob-b", "title": "B", "priority": 1, "score": 0.8, "unblocks_count": 2},
                        {"id": "frob-c", "title": "C", "priority": 2, "score": 0.7, "unblocks_count": 1},
                    ]
                }
            }
        )
        fake_proc = subprocess.CompletedProcess(args=["bv", "--robot-triage"], returncode=0, stdout=fake_bv, stderr="")
        with patch("swarm_frontier.subprocess.run", return_value=fake_proc):
            for n_agents in (0, -1, -5):
                out = bv_fallback_frontier(Path.cwd(), n_agents)
                self.assertEqual(out["total_ready"], 3)
                self.assertEqual(out["positive_weight_ready"], 0)
                self.assertEqual(out["agent_assignments"], [])

    def test_open_readonly_db_special_chars_and_closes_on_busy(self) -> None:
        from unittest.mock import patch
        from swarm_frontier import open_readonly_db

        with tempfile.TemporaryDirectory() as tmp:
            special_dir = Path(tmp) / "dir#1?x=2%20test"
            special_dir.mkdir()
            db = special_dir / "beads#main.db"
            _create_test_db(
                db,
                [BeadRecord("frob-bd-001", "[BD-001] Core", "open", 0, "task", "", "", ("m0",), 0)],
                [],
            )
            conn = open_readonly_db(db)
            try:
                row = conn.execute("SELECT id FROM issues").fetchone()
                self.assertEqual(row["id"], "frob-bd-001")
                # Must be strictly read-only.
                with self.assertRaises(sqlite3.OperationalError):
                    conn.execute("DELETE FROM issues")
            finally:
                conn.close()
            # Must NOT have created a stray truncated file before `#` or `?`.
            self.assertFalse((Path(tmp) / "dir").exists())
            self.assertFalse((special_dir / "beads").exists())

            # Busy probe failure must close every opened connection before retrying/raising.
            closed_count = 0

            class FakeConn:
                row_factory = None

                def execute(self, _sql):
                    raise sqlite3.OperationalError("database is locked")

                def close(self):
                    nonlocal closed_count
                    closed_count += 1

            with patch("swarm_frontier.sqlite3.connect", return_value=FakeConn()):
                with self.assertRaises(sqlite3.OperationalError):
                    open_readonly_db(db, max_wait_s=0.01)
            self.assertGreaterEqual(closed_count, 1)

    def test_assigned_open_bead_excluded_and_celf_expands_under_lock_collisions(self) -> None:
        beads = {
            "frob-bd-044": BeadRecord(
                "frob-bd-044", "[BD-044] M0 exit", "open", 0, "task", "", "M0 exit", ("m0", "m0-exit"), 0
            ),
            "frob-assigned": BeadRecord(
                "frob-assigned",
                "[BD-001] Already claimed",
                "open",
                0,
                "task",
                "AmberForest",
                "crates/frob-core/src/lib.rs",
                ("m0",),
                0,
            ),
        }
        edges = [("frob-assigned", "frob-bd-044")]
        # 28 high-fanout ready beads all contending on frob-core (exceeds initial CELF window 24).
        for i in range(1, 29):
            bid = f"frob-core-hot-{i:02d}"
            beads[bid] = BeadRecord(
                bid,
                f"[BD-1{i:02d}] Hot core {i}",
                "open",
                0,
                "task",
                "",
                "crates/frob-core/src/lib.rs",
                ("m0",),
                0,
            )
            edges.append((bid, "frob-bd-044"))
            for j in range(1, 4):
                leaf = f"frob-core-leaf-{i:02d}-{j}"
                beads[leaf] = BeadRecord(leaf, f"Leaf {i}-{j}", "open", 1, "task", "", "", ("m0",), 0)
                edges.append((bid, leaf))

        # 3 disjoint-crate ready beads with lower marginal cone than the 28 frob-core beads.
        disjoint = [
            ("frob-disj-cert", "crates/frob-cert/src/lib.rs"),
            ("frob-disj-cli", "crates/frob-cli/src/lib.rs"),
            ("frob-disj-arena", "crates/frob-arena/src/lib.rs"),
        ]
        for bid, path_desc in disjoint:
            beads[bid] = BeadRecord(bid, f"[BD-900] {bid}", "open", 1, "task", "", path_desc, ("m0",), 0)
            edges.append((bid, "frob-bd-044"))

        out = compute_frontier_from_graph(beads, edges, n_agents=4, m0_sink_token="BD-044")
        assigned_ids = [a["id"] for a in out["agent_assignments"]]
        self.assertNotIn("frob-assigned", assigned_ids)
        self.assertEqual(len(assigned_ids), 4, f"expected 4 disjoint slots filled, got {assigned_ids}")
        for bid, _ in disjoint:
            self.assertIn(bid, assigned_ids)

    def test_bv_fallback_handles_null_triage_and_bad_json_cleanly(self) -> None:
        from unittest.mock import patch
        from swarm_frontier import bv_fallback_frontier, main as sf_main

        null_triage = json.dumps(
            {
                "triage": None,
                "recommendations": [
                    {"id": "frob-x", "title": "[BD-007] Fallback", "priority": 0, "score": 0.9, "unblocks_count": 2}
                ],
            }
        )
        ok_proc = subprocess.CompletedProcess(args=["bv"], returncode=0, stdout=null_triage, stderr="")
        with patch("swarm_frontier.subprocess.run", return_value=ok_proc):
            out = bv_fallback_frontier(Path.cwd(), 2)
        self.assertEqual([a["id"] for a in out["agent_assignments"]], ["frob-x"])

        for bad_stdout in ("[]", '{"triage": null, "recommendations": "bad"}'):
            bad_proc = subprocess.CompletedProcess(args=["bv"], returncode=0, stdout=bad_stdout, stderr="")
            with patch("swarm_frontier.subprocess.run", return_value=bad_proc):
                with self.assertRaises(RuntimeError):
                    bv_fallback_frontier(Path.cwd(), 2)

        with patch("swarm_frontier.bv_fallback_frontier", side_effect=RuntimeError("bv unavailable")):
            rc = sf_main(["--bv-fallback-only", "--json"])
        self.assertEqual(rc, 3)


if __name__ == "__main__":
    unittest.main()

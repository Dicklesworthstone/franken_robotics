#!/usr/bin/env python3
"""Product-First Monotone Submodular Swarm Frontier Selector (RCB-10, Lever M2).

Reads `.beads/beads.db` strictly read-only (with 3 s jittered retry + `bv --robot-triage`
fallback `scheduler_mode = "bv-fallback"`), verifies DAG acyclicity via Kahn's algorithm,
computes Lengauer-Tarjan dominators rooted at M0 (`BD-044`) and M1 (`RCB-07`) milestone
sinks, applies anti-ceremony product weights (`w_prod = 0` for quarantined Kitchen churn
and deferred M2-M8 TOML registries), runs Minoux CELF (`1 - 1/e`) submodular selection,
assigns lock-disjoint ready work for N agents, and ranks the top-K M0/M1 critical-path
`review-notes-open` beads for triage.

Emits `frob.swarm-frontier/1` JSON.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import re
import sqlite3
import subprocess
import sys
import time
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple
from urllib.parse import quote

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

from dag_math import (  # noqa: E402
    CycleError,
    build_adjacency,
    celf_submodular_select,
    dominator_subtree_sizes,
    greedy_lock_disjoint_assign,
    kahn_toposort,
    lengauer_tarjan_dominators,
    reachable_from,
    reverse_edges,
)

SCHEMA_ID = "frob.swarm-frontier/1"

KITCHEN_TOKENS = (
    "kitchen",
    "badas",
    "pasta",
    "optimus",
    "steering_lane",
    "steering_compound",
    "steering-sign",
    "commissary",
    "minestrone",
)

REGISTRY_ONLY_TOKENS = (
    "-ka]",
    "-cx]",
    "-ref]",
    "known_answers.toml",
    "counterexamples.toml",
    "controls.toml",
    "pilots.toml",
    "refusals.toml",
)

CRATE_LOCK_RE = re.compile(
    r"\b(frob-[a-z][a-z0-9-]+|xtask|worker/|lean/|surface/frob-mcp|"
    r"spark/frob-spark-(?:cuda|metal)|derive/frob-derive|bindings/frob-gymnasium|"
    r"scripts/lib/[a-z0-9_.-]+\.(?:py|sh)|tools/oracle/[a-z0-9_.-]+\.py|"
    r"scripts/admission/[a-z0-9_.-]+\.(?:py|sh)|scripts/precommit\.sh)\b"
)


@dataclass(frozen=True)
class BeadRecord:
    id: str
    title: str
    status: str
    priority: int
    issue_type: str
    assignee: str
    description: str
    labels: Tuple[str, ...]
    comment_count: int


def classify_product_weight(
    bead: BeadRecord,
    m0_dominators: Set[str],
    m1_dominators: Set[str],
    m0_cone: Optional[Set[str]] = None,
    m1_cone: Optional[Set[str]] = None,
) -> Tuple[float, str]:
    """Assign anti-ceremony product weight w_prod in {0, 1, 5, 10}.

    Returns (weight, category).
    """
    lbls = set(bead.labels)
    low_title = bead.title.lower()
    low_id = bead.id.lower()

    has_cones = bool(m0_cone) or bool(m1_cone)
    in_m0_m1_cone = (bool(m0_cone) and bead.id in m0_cone) or (
        bool(m1_cone) and bead.id in m1_cone
    )
    is_m0_m1_lbl = bool(lbls.intersection({"m0", "m1", "m0-exit", "m1-exit", "wp-84"}))
    is_m2_plus = bool(lbls.intersection({"m2", "m3", "m4", "m5", "m6", "m7", "m8"}))
    is_core_spine = bool(
        re.match(r"^\[(bd-\d+|nfp\d+-\d+|rcb-[0-9a-z]+|ubr-\d+|wp-84)\]", low_title)
    )
    is_registry_bead = bool(
        lbls.intersection({"registry", "known-answers", "counterexamples", "toml"})
        or any(tok in low_title for tok in REGISTRY_ONLY_TOKENS)
    )

    # 1. Quarantine Kitchen showcase churn during M0/M1 (ADR-WS-10, RISK-33).
    if not is_core_spine and not ("wp-84" in lbls):
        if (
            "kitchen" in lbls
            or "kitchen-realism" in lbls
            or any(tok in low_title or tok in low_id for tok in KITCHEN_TOKENS)
        ):
            return 0.0, "quarantined-kitchen"

    # 2. Quarantine deferred M2-M8 KA/CX/REF TOML registries during M0/M1.
    #    Even if a legacy planning pass stamped 'm1' on an M2-M8 chapter registry
    #    (e.g., Augur N25-CX/KA, Arena N24-KA), if it is outside the M0 & M1 exit
    #    cones and not core WP-84/BD spine, weight = 0 until M0 & M1 gates turn green.
    if is_registry_bead and not is_core_spine and not ("wp-84" in lbls):
        if (has_cones and not in_m0_m1_cone) or (is_m2_plus and not is_m0_m1_lbl):
            return 0.0, "deferred-m2-m8-registry"

    # 3. M0/M1 dominators and core product spine crates get top weight = 10.
    if bead.id in m0_dominators or bead.id in m1_dominators:
        return 10.0, "m0-m1-dominator"
    if is_core_spine and (in_m0_m1_cone or is_m0_m1_lbl or not is_m2_plus):
        if "test" in lbls and re.match(r"^\[rcb-t\d+\]", low_title):
            return 5.0, "m0-m1-gate-test"
        return 10.0, "m0-m1-product-spine"

    # 4. M0/M1 tests, gates, and owner decisions get weight = 5.
    if in_m0_m1_cone or (is_m0_m1_lbl and not is_m2_plus):
        return 5.0, "m0-m1-gate-test"

    # 5. Other non-quarantined open product work.
    if bead.issue_type == "epic":
        return 0.0, "epic-container"
    return 1.0, "general-product"


def extract_lock_scopes(bead: BeadRecord) -> Set[str]:
    """Infer conservative Agent Mail crate/file lock scopes for collision avoidance."""
    text = f"{bead.title}\n{bead.description[:1200]}"
    found = set(CRATE_LOCK_RE.findall(text))
    # Remove read-only references that do not represent exclusive write locks.
    found.difference_update(
        {
            "frob-ref-701",
            "frob-ref-704",
            "frob-ref-722",
            "frob-ref-761",
            "frob-ref-790",
            "frob-ref-610",
            "frob-e2e",
            "frob-launch",
        }
    )
    if not found:
        # Fall back to bead's own ID so unrelated un-scoped beads never falsely collide.
        return {f"bead:{bead.id}"}
    return found


def open_readonly_db(db_path: Path, max_wait_s: float = 3.0) -> sqlite3.Connection:
    """Open SQLite tracker strictly read-only with jittered SQLITE_BUSY retry."""
    uri = f"file:{quote(str(db_path.resolve()), safe='/')}?mode=ro"
    deadline = time.monotonic() + max_wait_s
    attempt = 0
    while True:
        conn: Optional[sqlite3.Connection] = None
        try:
            conn = sqlite3.connect(uri, uri=True, timeout=0.5)
            conn.row_factory = sqlite3.Row
            # Probe read access immediately so locked DB triggers retry cleanly.
            conn.execute("SELECT 1 FROM issues LIMIT 1").fetchone()
            return conn
        except sqlite3.OperationalError as exc:
            if conn is not None:
                conn.close()
            attempt += 1
            if "locked" not in str(exc).lower() and "busy" not in str(exc).lower():
                raise
            if time.monotonic() >= deadline:
                raise
            time.sleep(min(0.25, 0.05 * attempt) + random.uniform(0.0, 0.05))
        except BaseException:
            if conn is not None:
                conn.close()
            raise


def load_graph_from_db(
    db_path: Path,
) -> Tuple[Dict[str, BeadRecord], List[Tuple[str, str]]]:
    """Load all non-closed beads and blocking edges (blocker -> blocked) read-only."""
    conn = open_readonly_db(db_path)
    try:
        rows = conn.execute(
            """
            SELECT id, title, status, priority, issue_type,
                   COALESCE(assignee, '') AS assignee,
                   COALESCE(description, '') AS description
            FROM issues
            WHERE status NOT IN ('closed', 'cancelled', 'tombstone')
            """
        ).fetchall()

        labels_by_id: Dict[str, List[str]] = defaultdict(list)
        for lr in conn.execute("SELECT issue_id, label FROM labels").fetchall():
            labels_by_id[lr["issue_id"]].append(lr["label"])

        comments_by_id: Dict[str, int] = defaultdict(int)
        for cr in conn.execute(
            "SELECT issue_id, COUNT(*) AS cnt FROM comments GROUP BY issue_id"
        ).fetchall():
            comments_by_id[cr["issue_id"]] = int(cr["cnt"])

        beads: Dict[str, BeadRecord] = {}
        for r in rows:
            bid = r["id"]
            beads[bid] = BeadRecord(
                id=bid,
                title=r["title"] or "",
                status=r["status"] or "open",
                priority=int(r["priority"]) if r["priority"] is not None else 2,
                issue_type=r["issue_type"] or "task",
                assignee=r["assignee"] or "",
                description=r["description"] or "",
                labels=tuple(sorted(labels_by_id.get(bid, ()))),
                comment_count=comments_by_id.get(bid, 0),
            )

        # In beads_rust: issue_id depends_on depends_on_id with type='blocks'
        # means depends_on_id BLOCKS issue_id (edge: blocker -> blocked).
        edges: List[Tuple[str, str]] = []
        for dr in conn.execute(
            "SELECT issue_id, depends_on_id FROM dependencies WHERE type = 'blocks'"
        ).fetchall():
            blocker = dr["depends_on_id"]
            blocked = dr["issue_id"]
            if blocker in beads and blocked in beads:
                edges.append((blocker, blocked))

        return beads, edges
    finally:
        conn.close()


def resolve_sink_id(beads: Mapping[str, BeadRecord], token: str) -> Optional[str]:
    """Resolve a sink by exact bead ID or `[KEY]` title prefix."""
    if token in beads:
        return token
    prefix = f"[{token.upper()}]"
    for bid, b in sorted(beads.items()):
        if b.title.upper().startswith(prefix):
            return bid
    return None


def compute_frontier_from_graph(
    beads: Mapping[str, BeadRecord],
    edges: Sequence[Tuple[str, str]],
    n_agents: int = 6,
    top_review_notes: int = 50,
    m0_sink_token: str = "BD-044",
    m1_sink_token: str = "RCB-07",
) -> Dict[str, Any]:
    """Run Kahn + Lengauer-Tarjan + CELF + lock-disjoint assignment over in-memory graph."""
    t0 = time.monotonic()
    node_ids = sorted(beads.keys())

    # 1. Exact Kahn cycle check — aborts loud with CycleError on any cycle!
    topo_order = kahn_toposort(node_ids, edges)
    fwd_adj = build_adjacency(node_ids, edges)
    rev_edges = reverse_edges(edges)

    # Identify open blockers for every bead (ready = open, unassigned, 0 open blockers, non-epic).
    blockers_of: Dict[str, Set[str]] = defaultdict(set)
    for blocker, blocked in edges:
        if blocker in beads and blocked in beads and blocker != blocked:
            blockers_of[blocked].add(blocker)

    # 2. Compute Lengauer-Tarjan dominator trees on reverse-dependency graph rooted at M0 & M1 sinks.
    m0_sink = resolve_sink_id(beads, m0_sink_token)
    m1_sink = resolve_sink_id(beads, m1_sink_token)

    m0_idom = lengauer_tarjan_dominators(node_ids, rev_edges, m0_sink) if m0_sink else {}
    m1_idom = lengauer_tarjan_dominators(node_ids, rev_edges, m1_sink) if m1_sink else {}
    m0_dom_sizes = dominator_subtree_sizes(m0_idom) if m0_idom else {}
    m1_dom_sizes = dominator_subtree_sizes(m1_idom) if m1_idom else {}

    # Nodes that strictly dominate >= 2 nodes in the sink's reverse cone (or are direct non-trivial bottlenecks)
    # plus direct ancestors of M0/M1 sinks.
    m0_dom_set = {u for u, sz in m0_dom_sizes.items() if sz >= 2 or u == m0_sink}
    m1_dom_set = {u for u, sz in m1_dom_sizes.items() if sz >= 2 or u == m1_sink}

    # 3. Classify anti-ceremony product weights for every open bead.
    m0_cone = set(m0_idom.keys())
    m1_cone = set(m1_idom.keys())
    weights: Dict[str, float] = {}
    categories: Dict[str, str] = {}
    quarantined_kitchen = 0
    deferred_registry = 0
    for bid in node_ids:
        w, cat = classify_product_weight(
            beads[bid], m0_dom_set, m1_dom_set, m0_cone=m0_cone, m1_cone=m1_cone
        )
        weights[bid] = w
        categories[bid] = cat
        if cat == "quarantined-kitchen":
            quarantined_kitchen += 1
        elif cat == "deferred-m2-m8-registry":
            deferred_registry += 1

    # 4. Precompute downstream reachability sets via reverse topological DP (fast O(V + E) sets).
    reach: Dict[str, Set[str]] = {u: {u} for u in node_ids}
    for u in reversed(topo_order):
        r_u = reach[u]
        for v in fwd_adj[u]:
            r_u.update(reach[v])

    # 5. Ready candidates (status == 'open', unassigned, 0 open blockers, non-epic) with positive product weight.
    all_ready = [
        bid
        for bid in node_ids
        if beads[bid].status == "open"
        and not beads[bid].assignee
        and beads[bid].issue_type != "epic"
        and len(blockers_of.get(bid, ())) == 0
    ]
    positive_ready = [bid for bid in all_ready if weights[bid] > 0.0]

    # Select top batch via Minoux CELF monotone submodular maximization.
    # If lock-scope collisions prevent filling all `n_agents` slots from the initial window,
    # expand CELF over the full `positive_ready` pool so disjoint candidates are never starved.
    celf_k = min(len(positive_ready), max(n_agents * 4, 24))
    celf_ranked, total_util, evals_saved = celf_submodular_select(
        positive_ready, reach, weights, celf_k
    )

    ranked_ids = [cid for cid, _, _ in celf_ranked]
    marginal_map = {cid: gain for cid, gain, _ in celf_ranked}
    lock_map = {cid: extract_lock_scopes(beads[cid]) for cid in ranked_ids}

    assigned_ids, lock_skipped = greedy_lock_disjoint_assign(ranked_ids, lock_map, n_agents)
    if len(assigned_ids) < n_agents and celf_k < len(positive_ready):
        celf_ranked, total_util, evals_saved = celf_submodular_select(
            positive_ready, reach, weights, len(positive_ready)
        )
        ranked_ids = [cid for cid, _, _ in celf_ranked]
        marginal_map = {cid: gain for cid, gain, _ in celf_ranked}
        lock_map = {cid: extract_lock_scopes(beads[cid]) for cid in ranked_ids}
        assigned_ids, lock_skipped = greedy_lock_disjoint_assign(ranked_ids, lock_map, n_agents)

    assignments = []
    for slot, cid in enumerate(assigned_ids, 1):
        b = beads[cid]
        assignments.append(
            {
                "agent_slot": slot,
                "id": cid,
                "title": b.title,
                "priority": b.priority,
                "category": categories[cid],
                "self_weight": weights[cid],
                "marginal_product_utility": round(marginal_map[cid], 3),
                "downstream_count": len(reach[cid]) - 1,
                "in_m0_cone": cid in m0_idom,
                "in_m1_cone": cid in m1_idom,
                "m0_dom_subtree": m0_dom_sizes.get(cid, 0),
                "m1_dom_subtree": m1_dom_sizes.get(cid, 0),
                "lock_scopes": sorted(lock_map[cid]),
            }
        )

    # 6. Top-K M0/M1 critical-path `review-notes-open` beads ranked by dominator + CELF utility.
    #    Strictly prioritize beads in the M0/M1 milestone cones first; each review-notes bead
    #    carries a direct triage element `rn:<id>` weighted by its product weight and dominator
    #    bottleneck subtree size so set-coverage submodularity preserves strict ranking across
    #    M0/M1 critical-path nodes even when an upstream root shares downstream reachability.
    rn_candidates = [
        bid
        for bid in node_ids
        if "review-notes-open" in beads[bid].labels and weights[bid] > 0.0
    ]
    cone_rn = [bid for bid in rn_candidates if bid in m0_cone or bid in m1_cone]
    if len(cone_rn) >= top_review_notes:
        rn_pool = cone_rn
    else:
        lbl_rn = [
            bid
            for bid in rn_candidates
            if bid in m0_cone
            or bid in m1_cone
            or bool(set(beads[bid].labels).intersection({"m0", "m1", "wp-84"}))
        ]
        rn_pool = lbl_rn if len(lbl_rn) >= top_review_notes else rn_candidates

    rn_weights = dict(weights)
    rn_cov: Dict[str, Set[str]] = {}
    for bid in rn_pool:
        dom_boost = 1.0 + float(m0_dom_sizes.get(bid, 0) + m1_dom_sizes.get(bid, 0))
        rn_key = f"rn:{bid}"
        rn_weights[rn_key] = weights[bid] * dom_boost
        # Restrict shared reachability coverage to M0/M1 cone when cones exist so M2-M8
        # fanout cannot overshadow M0/M1 critical-path review-notes triage.
        if m0_cone or m1_cone:
            scoped_reach = {u for u in reach[bid] if u in m0_cone or u in m1_cone}
        else:
            scoped_reach = set(reach[bid])
        scoped_reach.add(rn_key)
        rn_cov[bid] = scoped_reach

    rn_selected, rn_total_util, _ = celf_submodular_select(
        rn_pool, rn_cov, rn_weights, top_review_notes
    )

    review_notes_list = []
    for rank_idx, (cid, mgain, cum) in enumerate(rn_selected, 1):
        b = beads[cid]
        review_notes_list.append(
            {
                "rank": rank_idx,
                "id": cid,
                "title": b.title,
                "priority": b.priority,
                "status": b.status,
                "category": categories[cid],
                "marginal_product_utility": round(mgain, 3),
                "cumulative_utility": round(cum, 3),
                "downstream_count": len(reach[cid]) - 1,
                "in_m0_cone": cid in m0_idom,
                "in_m1_cone": cid in m1_idom,
                "comment_count": b.comment_count,
                "labels": list(b.labels),
            }
        )

    elapsed_ms = round((time.monotonic() - t0) * 1000.0, 2)

    return {
        "schema": SCHEMA_ID,
        "scheduler_mode": "exact-celf-dominator",
        "m0_sink": m0_sink,
        "m1_sink": m1_sink,
        "total_open": len(node_ids),
        "total_ready": len(all_ready),
        "positive_weight_ready": len(positive_ready),
        "quarantined_kitchen_count": quarantined_kitchen,
        "deferred_registry_count": deferred_registry,
        "m0_dominator_count": len(m0_dom_set),
        "m1_dominator_count": len(m1_dom_set),
        "celf_total_utility": round(total_util, 3),
        "celf_evaluations_saved": evals_saved,
        "agent_assignments": assignments,
        "lock_conflicts_skipped": [
            {"id": cid, "conflicting_locks": locks} for cid, locks in lock_skipped
        ],
        "review_notes_open_total": sum(
            1 for b in beads.values() if "review-notes-open" in b.labels
        ),
        "review_notes_top_k_utility": round(rn_total_util, 3),
        "review_notes_top_k": review_notes_list,
        "elapsed_ms": elapsed_ms,
    }


def bv_fallback_frontier(repo_root: Path, n_agents: int) -> Dict[str, Any]:
    """Fallback mode invoking `bv --robot-triage` when `.beads/beads.db` is unavailable."""
    t0 = time.monotonic()
    res = subprocess.run(
        ["bv", "--robot-triage"],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        timeout=30,
    )
    if res.returncode != 0:
        raise RuntimeError(f"bv --robot-triage fallback failed: {res.stderr.strip()}")
    try:
        raw = json.loads(res.stdout)
    except json.JSONDecodeError as exc:
        raise RuntimeError(f"bv --robot-triage returned invalid JSON: {exc}") from exc
    if not isinstance(raw, dict):
        raise RuntimeError("bv --robot-triage returned non-object JSON")
    triage_obj = raw.get("triage")
    recs = (
        (triage_obj.get("recommendations") if isinstance(triage_obj, dict) else None)
        or raw.get("recommendations")
        or []
    )
    if not isinstance(recs, list):
        raise RuntimeError("bv --robot-triage returned non-list recommendations")
    limit = max(0, n_agents)
    assignments = []
    for idx, rec in enumerate(recs[:limit], 1):
        assignments.append(
            {
                "agent_slot": idx,
                "id": rec.get("id", ""),
                "title": rec.get("title", ""),
                "priority": rec.get("priority", 2),
                "category": "bv-fallback",
                "self_weight": 1.0,
                "marginal_product_utility": float(rec.get("score", 0.0)),
                "downstream_count": int(rec.get("unblocks_count", 0)),
                "in_m0_cone": False,
                "in_m1_cone": False,
                "m0_dom_subtree": 0,
                "m1_dom_subtree": 0,
                "lock_scopes": [f"bead:{rec.get('id', '')}"],
            }
        )
    return {
        "schema": SCHEMA_ID,
        "scheduler_mode": "bv-fallback",
        "m0_sink": None,
        "m1_sink": None,
        "total_open": 0,
        "total_ready": len(recs),
        "positive_weight_ready": len(assignments),
        "quarantined_kitchen_count": 0,
        "deferred_registry_count": 0,
        "m0_dominator_count": 0,
        "m1_dominator_count": 0,
        "celf_total_utility": 0.0,
        "celf_evaluations_saved": 0,
        "agent_assignments": assignments,
        "lock_conflicts_skipped": [],
        "review_notes_open_total": 0,
        "review_notes_top_k_utility": 0.0,
        "review_notes_top_k": [],
        "elapsed_ms": round((time.monotonic() - t0) * 1000.0, 2),
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Product-first monotone submodular (CELF + Lengauer-Tarjan) swarm frontier selector."
    )
    parser.add_argument(
        "--db",
        type=Path,
        default=Path(".beads/beads.db"),
        help="Path to beads SQLite database (opened strictly read-only).",
    )
    parser.add_argument(
        "--agents",
        type=int,
        default=6,
        help="Number of lock-disjoint ready beads to assign.",
    )
    parser.add_argument(
        "--top-review-notes",
        type=int,
        default=50,
        help="Number of top M0/M1 critical-path review-notes-open beads to rank.",
    )
    parser.add_argument("--m0-sink", default="BD-044", help="M0 exit sink key or ID.")
    parser.add_argument("--m1-sink", default="RCB-07", help="M1 exit sink key or ID.")
    parser.add_argument(
        "--bv-fallback-only",
        action="store_true",
        help="Force fallback to `bv --robot-triage` (testing fallback path).",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit canonical frob.swarm-frontier/1 JSON to stdout.",
    )
    args = parser.parse_args(argv)

    db_resolved = args.db.resolve()
    repo_root = db_resolved.parent.parent if db_resolved.parent.name == ".beads" else Path.cwd()
    if args.bv_fallback_only:
        try:
            payload = bv_fallback_frontier(repo_root, args.agents)
        except (OSError, subprocess.SubprocessError, RuntimeError) as exc:
            print(f"swarm_frontier: bv fallback error: {exc}", file=sys.stderr)
            return 3
    else:
        try:
            beads, edges = load_graph_from_db(args.db)
            payload = compute_frontier_from_graph(
                beads,
                edges,
                n_agents=args.agents,
                top_review_notes=args.top_review_notes,
                m0_sink_token=args.m0_sink,
                m1_sink_token=args.m1_sink,
            )
        except CycleError as exc:
            err = {
                "schema": SCHEMA_ID,
                "error": "cycle-detected",
                "cycle": exc.cycle,
                "message": str(exc),
            }
            print(json.dumps(err, indent=2), file=sys.stderr)
            return 2
        except sqlite3.OperationalError as exc:
            if "locked" in str(exc).lower() or "busy" in str(exc).lower():
                try:
                    payload = bv_fallback_frontier(repo_root, args.agents)
                except (OSError, subprocess.SubprocessError, RuntimeError) as fb_exc:
                    print(f"swarm_frontier: bv fallback error: {fb_exc}", file=sys.stderr)
                    return 3
            else:
                print(f"swarm_frontier: database error: {exc}", file=sys.stderr)
                return 3

    if args.json:
        print(json.dumps(payload, indent=2, sort_keys=True))
    else:
        print(
            f"Swarm Frontier ({payload['scheduler_mode']}, {payload['elapsed_ms']} ms): "
            f"{payload['total_open']} open, {payload['total_ready']} ready, "
            f"{payload['quarantined_kitchen_count']} Kitchen quarantined, "
            f"{payload['deferred_registry_count']} deferred registries"
        )
        print("\nTop Lock-Disjoint Agent Assignments:")
        for a in payload["agent_assignments"]:
            print(
                f"  Slot {a['agent_slot']}: [{a['id']}] P{a['priority']} "
                f"gain={a['marginal_product_utility']} ({a['category']}) - {a['title'][:78]}"
            )
        print(f"\nTop {len(payload['review_notes_top_k'])} M0/M1 review-notes-open beads:")
        for rn in payload["review_notes_top_k"][:10]:
            print(
                f"  #{rn['rank']:02d} [{rn['id']}] gain={rn['marginal_product_utility']} "
                f"down={rn['downstream_count']} - {rn['title'][:74]}"
            )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

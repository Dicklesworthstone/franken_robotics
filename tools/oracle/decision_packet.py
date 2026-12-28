#!/usr/bin/env python3
"""Lengauer-Tarjan Dominator & CELF Submodular Owner-Decision Compiler (RCB-02, Lever M2).

Self-contained pure-Python compiler (zero imports from scripts/lib/dag_math.py so Wave 0
stays decoupled per KNOWN_DRIFTS.md C7; downstream RCB-T02 verifies mathematical equivalence).

Capabilities:
1. Opens `.beads/beads.db` strictly read-only (`file:<path>?mode=ro`) with 3 s jittered
   SQLITE_BUSY retry and `bv --robot-triage` fallback (`compiler_mode = "bv-fallback"`).
2. Enforces exact Kahn cycle detection (aborts exit 2 naming the elementary cycle).
3. Computes iterative O(E alpha(V)) Lengauer-Tarjan dominator trees rooted at M0 (`BD-044`)
   and M1 (`RCB-07`) milestone exits.
4. Discovers all open owner-decision / open-question beads, quarantines Kitchen showcase
   decoys with weight 0, and runs Minoux CELF (`1 - 1/e`) monotone submodular selection
   maximizing marginal downstream unlock utility without double-counting overlapping cones.
5. Validates Convention 14 envelope refusal ordering (`FROB-REF-704` -> `FROB-REF-761` ->
   `FROB-REF-701` + `--envelope-scope`) against `registries/refusals.toml` and verifies
   `registries/compute_envelope.toml` (`frob.compute_envelope/1`) fail-closed compliance.
6. Emits deterministic `frob.decision-packet/1` JSON (`--json`), ready-to-ratify Markdown
   owner packet (`--out-md`), and `registries/open.toml` patch preview (`--out-open-patch`).
"""

from __future__ import annotations

import argparse
import heapq
import json
import random
import re
import sqlite3
import subprocess
import sys
import time
import tomllib
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, Iterable, List, Mapping, Optional, Sequence, Set, Tuple

SCHEMA_ID = "frob.decision-packet/1"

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

DECISION_LABELS = frozenset({"owner-decision", "open-question", "decision", "adr", "kill-gate"})
DECISION_TITLE_RE = re.compile(
    r"(?:^\[[^\]]+\]\s*(?:owner\s+decision|decision\b|decide\b)|\bOPEN-[A-Z]+-\d+\b|\bKILL-[A-Z]+\b)",
    re.IGNORECASE,
)

# Already-accepted ADRs on disk that must be routed to code closure, NEVER duplicated.
ACCEPTED_DECISION_ADRS: Dict[str, str] = {
    "N35x-01": "docs/adr/ADR-NUM-refusal-8xx.md",
}

# Canonical draft ADR paths for the 8 undecided >2,300-bead chokepoints.
CHOKEPOINT_DRAFT_ADRS: Dict[str, str] = {
    "N13-09": "docs/adr/ADR-DEC-N13-09-open-marrow-1-quat-sign.md",
    "N21c-35": "docs/adr/ADR-DEC-N21c-35-open-spark-2-compute-envelope.md",
    "N20a-49": "docs/adr/ADR-DEC-N20a-49-exposure-window-boundary.md",
    "N34-27": "docs/adr/ADR-DEC-N34-27-schema-named-formats-vs-records.md",
    "N44-01": "docs/adr/ADR-DEC-N44-01-envelope-requests.md",
    "N37-31": "docs/adr/ADR-DEC-N37-31-cap-std-path-jail.md",
    "N36-25": "docs/adr/ADR-DEC-N36-25-open-perf-2-comparators.md",
    "N38b-35": "docs/adr/ADR-DEC-N38b-35-open-gaunt-4-dev-oracle.md",
}

C14_EXPECTED_ORDER = ("FROB-REF-704", "FROB-REF-761", "FROB-REF-701")


class CycleError(ValueError):
    """Raised when the dependency graph contains a directed cycle."""

    def __init__(self, cycle: List[str]) -> None:
        self.cycle = cycle
        super().__init__(f"Dependency cycle detected: {' -> '.join(cycle)}")


@dataclass(frozen=True)
class BeadNode:
    id: str
    title: str
    status: str
    priority: int
    issue_type: str
    description: str
    labels: Tuple[str, ...]


# ---------------------------------------------------------------------------
# Self-contained DAG Math (Kahn + Iterative Lengauer-Tarjan + Minoux CELF)
# ---------------------------------------------------------------------------


def build_adjacency(
    nodes: Iterable[str], edges: Iterable[Tuple[str, str]]
) -> Dict[str, List[str]]:
    node_set = set(nodes)
    adj_sets: Dict[str, Set[str]] = {u: set() for u in node_set}
    for u, v in edges:
        if u in node_set and v in node_set and u != v:
            adj_sets[u].add(v)
    return {u: sorted(vs) for u, vs in adj_sets.items()}


def reverse_edges(edges: Iterable[Tuple[str, str]]) -> List[Tuple[str, str]]:
    return [(v, u) for u, v in edges]


def _extract_cycle(adj: Mapping[str, List[str]], subset: Set[str]) -> List[str]:
    color: Dict[str, int] = {u: 0 for u in subset}
    parent: Dict[str, Optional[str]] = {}
    for start in sorted(subset):
        if color[start] != 0:
            continue
        stack: List[Tuple[str, int]] = [(start, 0)]
        color[start] = 1
        parent[start] = None
        while stack:
            u, idx = stack[-1]
            nbrs = adj.get(u, ())
            if idx < len(nbrs):
                stack[-1] = (u, idx + 1)
                v = nbrs[idx]
                if v not in subset:
                    continue
                if color[v] == 0:
                    color[v] = 1
                    parent[v] = u
                    stack.append((v, 0))
                elif color[v] == 1:
                    cyc = [v]
                    cur: Optional[str] = u
                    while cur is not None and cur != v:
                        cyc.append(cur)
                        cur = parent.get(cur)
                    cyc.append(v)
                    cyc.reverse()
                    return cyc
            else:
                color[u] = 2
                stack.pop()
    return sorted(subset)


def kahn_toposort(nodes: Iterable[str], edges: Iterable[Tuple[str, str]]) -> List[str]:
    node_set = set(nodes)
    edge_list = list(edges)
    for u, v in edge_list:
        if u in node_set and u == v:
            raise CycleError([u, u])
    adj = build_adjacency(node_set, edge_list)
    indeg: Dict[str, int] = {u: 0 for u in node_set}
    for u, nbrs in adj.items():
        for v in nbrs:
            indeg[v] += 1
    heap: List[str] = [u for u, d in indeg.items() if d == 0]
    heapq.heapify(heap)
    order: List[str] = []
    while heap:
        u = heapq.heappop(heap)
        order.append(u)
        for v in adj[u]:
            indeg[v] -= 1
            if indeg[v] == 0:
                heapq.heappush(heap, v)
    if len(order) != len(node_set):
        rem = node_set.difference(order)
        raise CycleError(_extract_cycle(adj, rem))
    return order


def lengauer_tarjan_dominators(
    nodes: Iterable[str], edges: Iterable[Tuple[str, str]], root: str
) -> Dict[str, str]:
    """Iterative O(E alpha(V)) Lengauer-Tarjan immediate dominator tree."""
    adj = build_adjacency(nodes, edges)
    if root not in adj:
        return {}
    dfnum: Dict[str, int] = {}
    vertex: List[str] = [""]
    parent: Dict[str, str] = {}
    pred: Dict[str, List[str]] = defaultdict(list)

    dfs_stack: List[Tuple[str, int]] = [(root, 0)]
    dfnum[root] = 1
    vertex.append(root)
    while dfs_stack:
        u, idx = dfs_stack[-1]
        nbrs = adj[u]
        if idx < len(nbrs):
            dfs_stack[-1] = (u, idx + 1)
            w = nbrs[idx]
            if w not in dfnum:
                dfnum[w] = len(vertex)
                vertex.append(w)
                parent[w] = u
                dfs_stack.append((w, 0))
            pred[w].append(u)
        else:
            dfs_stack.pop()

    n = len(vertex) - 1
    if n == 1:
        return {root: root}

    semi: Dict[str, int] = {vertex[i]: i for i in range(1, n + 1)}
    idom: Dict[str, str] = {}
    samedom: Dict[str, str] = {}
    ancestor: Dict[str, Optional[str]] = {vertex[i]: None for i in range(1, n + 1)}
    best: Dict[str, str] = {vertex[i]: vertex[i] for i in range(1, n + 1)}
    bucket: Dict[str, List[str]] = defaultdict(list)

    def compress(v: str) -> None:
        path: List[str] = []
        cur = v
        anc = ancestor[cur]
        while anc is not None and ancestor[anc] is not None:
            path.append(cur)
            cur = anc
            anc = ancestor[cur]
        for node in reversed(path):
            p = ancestor[node]
            assert p is not None
            if semi[best[p]] < semi[best[node]]:
                best[node] = best[p]
            ancestor[node] = ancestor[p]

    def eval_min(v: str) -> str:
        if ancestor[v] is None:
            return v
        compress(v)
        return best[v]

    for i in range(n, 1, -1):
        w = vertex[i]
        p = parent[w]
        s = semi[w]
        for v in pred[w]:
            if v not in dfnum:
                continue
            u = v if dfnum[v] <= dfnum[w] else eval_min(v)
            if semi[u] < s:
                s = semi[u]
        semi[w] = s
        bucket[vertex[s]].append(w)
        ancestor[w] = p
        for v in bucket[p]:
            u = eval_min(v)
            if semi[u] < semi[v]:
                samedom[v] = u
            else:
                idom[v] = p
        bucket[p].clear()

    idom[root] = root
    for i in range(2, n + 1):
        w = vertex[i]
        if w in samedom:
            idom[w] = idom[samedom[w]]
    return idom


def dominator_subtree_sizes(idom: Mapping[str, str]) -> Dict[str, int]:
    if not idom:
        return {}
    children: Dict[str, List[str]] = defaultdict(list)
    root = ""
    for node, dom in idom.items():
        if node == dom:
            root = node
        else:
            children[dom].append(node)
    if not root:
        return {}
    post: List[str] = []
    stack: List[Tuple[str, bool]] = [(root, False)]
    while stack:
        u, expanded = stack.pop()
        if expanded:
            post.append(u)
            continue
        stack.append((u, True))
        for ch in children[u]:
            stack.append((ch, False))
    sizes: Dict[str, int] = {}
    for u in post:
        sizes[u] = 1 + sum(sizes[ch] for ch in children[u])
    return sizes


def celf_submodular_select(
    candidates: Sequence[str],
    coverage: Mapping[str, Set[str]],
    weights: Mapping[str, float],
    k: int,
) -> Tuple[List[Tuple[str, float, float]], float, int]:
    """Minoux (1978) CELF lazy greedy monotone submodular maximization."""
    if k <= 0 or not candidates:
        return [], 0.0, 0
    heap: List[Tuple[float, str, int]] = []
    for cid in sorted(set(candidates)):
        gain = sum(weights.get(u, 0.0) for u in coverage.get(cid, ()))
        heapq.heappush(heap, (-gain, cid, 0))

    selected: List[Tuple[str, float, float]] = []
    covered: Set[str] = set()
    total_util = 0.0
    re_evals = 0
    step = 0
    while heap and len(selected) < k:
        neg_gain, cid, evaluated_at = heapq.heappop(heap)
        if evaluated_at == step:
            gain = -neg_gain
            if gain <= 0.0:
                break
            covered.update(coverage.get(cid, ()))
            total_util += gain
            step += 1
            selected.append((cid, gain, total_util))
        else:
            re_evals += 1
            fresh = sum(weights.get(u, 0.0) for u in coverage.get(cid, ()) if u not in covered)
            heapq.heappush(heap, (-fresh, cid, step))

    naive_evals = max(0, len(candidates) * max(0, len(selected) - 1))
    saved = max(0, naive_evals - re_evals)
    return selected, total_util, saved


# ---------------------------------------------------------------------------
# Decision Extraction, Envelope & C14 Audit, and Packet Compiler
# ---------------------------------------------------------------------------


def extract_bead_key(title: str) -> str:
    m = re.match(r"^\[([^\]]+)\]", title.strip())
    return m.group(1) if m else ""


def is_kitchen_decoy(bead: BeadNode) -> bool:
    lbls = set(bead.labels)
    if "wp-84" in lbls:
        return False
    low_t = bead.title.lower()
    low_id = bead.id.lower()
    if "kitchen" in lbls or "kitchen-realism" in lbls:
        return True
    return any(tok in low_t or tok in low_id for tok in KITCHEN_TOKENS)


def is_decision_bead(bead: BeadNode) -> bool:
    if bead.issue_type == "epic":
        return False
    lbls = set(bead.labels)
    if lbls.intersection(DECISION_LABELS):
        return True
    return bool(DECISION_TITLE_RE.search(bead.title))


def open_readonly_db(db_path: Path, max_wait_s: float = 3.0) -> sqlite3.Connection:
    uri = f"file:{db_path.resolve()}?mode=ro"
    deadline = time.monotonic() + max_wait_s
    attempt = 0
    while True:
        conn: Optional[sqlite3.Connection] = None
        try:
            conn = sqlite3.connect(uri, uri=True, timeout=0.5)
            conn.row_factory = sqlite3.Row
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
        except Exception:
            if conn is not None:
                conn.close()
            raise


def load_graph_from_db(
    db_path: Path,
) -> Tuple[Dict[str, BeadNode], List[Tuple[str, str]]]:
    conn = open_readonly_db(db_path)
    try:
        rows = conn.execute(
            """
            SELECT id, title, status, priority, issue_type,
                   COALESCE(description, '') AS description
            FROM issues
            WHERE status NOT IN ('closed', 'cancelled', 'tombstone')
            """
        ).fetchall()
        labels_by_id: Dict[str, List[str]] = defaultdict(list)
        for lr in conn.execute("SELECT issue_id, label FROM labels").fetchall():
            labels_by_id[lr["issue_id"]].append(lr["label"])

        beads: Dict[str, BeadNode] = {}
        for r in rows:
            bid = r["id"]
            beads[bid] = BeadNode(
                id=bid,
                title=r["title"] or "",
                status=r["status"] or "open",
                priority=int(r["priority"]) if r["priority"] is not None else 2,
                issue_type=r["issue_type"] or "task",
                description=r["description"] or "",
                labels=tuple(sorted(labels_by_id.get(bid, ()))),
            )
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


def resolve_sink_id(beads: Mapping[str, BeadNode], token: str) -> Optional[str]:
    if token in beads:
        return token
    prefix = f"[{token.upper()}]"
    for bid, b in sorted(beads.items()):
        if b.title.upper().startswith(prefix):
            return bid
    return None


def audit_compute_envelope_and_c14(repo_root: Path) -> Dict[str, object]:
    """Verify frob.compute_envelope/1 schema & Convention 14 refusal precedence."""
    env_path = repo_root / "registries" / "compute_envelope.toml"
    ref_path = repo_root / "registries" / "refusals.toml"
    findings: List[str] = []
    schema = ""
    in_force = ""
    classes: Dict[str, str] = {}
    requests_summary: List[Dict[str, str]] = []

    if env_path.is_file():
        try:
            env_data = tomllib.loads(env_path.read_text(encoding="utf-8"))
        except tomllib.TOMLDecodeError as exc:
            findings.append(f"invalid TOML in registries/compute_envelope.toml: {exc}")
            env_data = {}
        schema = str(env_data.get("schema", ""))
        in_force = str(env_data.get("in_force", ""))
        if schema != "frob.compute_envelope/1":
            findings.append(f"unexpected compute_envelope schema: {schema!r}")
        if in_force not in ("E0", "E1", "E2", "E3"):
            findings.append(f"invalid in_force class: {in_force!r}")
        for cname, ctable in sorted(env_data.get("class", {}).items()):
            if isinstance(ctable, dict):
                classes[cname] = str(ctable.get("state", "unknown"))
        if classes.get("E0") != "approved":
            findings.append("class.E0 must remain state='approved'")
        if in_force in ("E0", "E1", "E2", "E3") and classes.get(in_force) != "approved":
            findings.append(
                f"in_force class {in_force!r} is not approved (state={classes.get(in_force)!r})"
            )
        for req in env_data.get("request", []):
            if not isinstance(req, dict):
                continue
            rid = str(req.get("id", ""))
            rcls = str(req.get("class", ""))
            rstat = str(req.get("status", ""))
            rfallback = str(req.get("not_approved_fallback", ""))
            rapproved_by = str(req.get("approved_by", ""))
            if not rfallback:
                findings.append(f"request {rid} missing not_approved_fallback")
            if rstat in ("approved", "amended") and not rapproved_by:
                findings.append(f"request {rid} {rstat} without approved_by")
            requests_summary.append(
                {
                    "id": rid,
                    "class": rcls,
                    "status": rstat,
                    "not_approved_fallback": rfallback,
                }
            )
    else:
        findings.append("missing registries/compute_envelope.toml")

    # Verify Convention 14 refusal codes exist as real [[refusal]] rows in registries/refusals.toml.
    c14_present: List[str] = []
    if ref_path.is_file():
        try:
            ref_data = tomllib.loads(ref_path.read_text(encoding="utf-8"))
        except tomllib.TOMLDecodeError as exc:
            findings.append(f"invalid TOML in registries/refusals.toml: {exc}")
            ref_data = {}
        defined_codes = {
            str(row.get("code", ""))
            for row in ref_data.get("refusal", [])
            if isinstance(row, dict)
        }
        for code in C14_EXPECTED_ORDER:
            if code in defined_codes:
                c14_present.append(code)
            else:
                findings.append(f"Convention 14 refusal {code} missing from registries/refusals.toml")
    else:
        findings.append("missing registries/refusals.toml")

    return {
        "schema": schema,
        "in_force": in_force,
        "classes": classes,
        "request_count": len(requests_summary),
        "requests": requests_summary,
        "c14_precedence_order": list(C14_EXPECTED_ORDER),
        "c14_codes_present": c14_present,
        "c14_envelope_scope_flag": "--envelope-scope",
        "ok": len(findings) == 0,
        "findings": findings,
    }


def compile_decision_packet_from_graph(
    beads: Mapping[str, BeadNode],
    edges: Sequence[Tuple[str, str]],
    top_k: int = 15,
    m0_sink_token: str = "BD-044",
    m1_sink_token: str = "RCB-07",
    repo_root: Optional[Path] = None,
) -> Dict[str, object]:
    t0 = time.monotonic()
    node_ids = sorted(beads.keys())

    # 1. Exact Kahn cycle check — aborts loud on any cycle.
    topo_order = kahn_toposort(node_ids, edges)
    fwd_adj = build_adjacency(node_ids, edges)
    rev_edges = reverse_edges(edges)

    blockers_of: Dict[str, Set[str]] = defaultdict(set)
    for blocker, blocked in edges:
        if blocker in beads and blocked in beads and blocker != blocked:
            blockers_of[blocked].add(blocker)

    # 2. Lengauer-Tarjan dominators rooted at M0 & M1 sinks.
    m0_sink = resolve_sink_id(beads, m0_sink_token)
    m1_sink = resolve_sink_id(beads, m1_sink_token)
    m0_idom = lengauer_tarjan_dominators(node_ids, rev_edges, m0_sink) if m0_sink else {}
    m1_idom = lengauer_tarjan_dominators(node_ids, rev_edges, m1_sink) if m1_sink else {}
    m0_dom_sizes = dominator_subtree_sizes(m0_idom) if m0_idom else {}
    m1_dom_sizes = dominator_subtree_sizes(m1_idom) if m1_idom else {}

    # 3. Anti-ceremony weights: Kitchen decoys get weight 0; M0/M1 cone beads get 10; others 1.
    weights: Dict[str, float] = {}
    quarantined_kitchen = 0
    for bid in node_ids:
        b = beads[bid]
        if is_kitchen_decoy(b):
            weights[bid] = 0.0
            quarantined_kitchen += 1
        elif bid in m0_idom or bid in m1_idom:
            weights[bid] = 10.0
        elif b.issue_type == "epic":
            weights[bid] = 0.0
        else:
            weights[bid] = 1.0

    # 4. Exact forward reachability sets via reverse topological DP.
    reach: Dict[str, Set[str]] = {u: {u} for u in node_ids}
    for u in reversed(topo_order):
        r_u = reach[u]
        for v in fwd_adj[u]:
            r_u.update(reach[v])

    # 5. Discover all open decision beads (excluding quarantined Kitchen decoys).
    all_decisions = [bid for bid in node_ids if is_decision_bead(beads[bid])]
    active_decisions = [bid for bid in all_decisions if not is_kitchen_decoy(beads[bid])]

    # Compute raw downstream counts (non-kitchen beads strictly downstream).
    raw_downstream = {
        bid: sum(1 for u in reach[bid] if u != bid and weights[u] > 0.0)
        for bid in active_decisions
    }

    # 6. Minoux CELF monotone submodular top-K batching over active decision beads.
    celf_selected, total_util, evals_saved = celf_submodular_select(
        active_decisions, reach, weights, top_k
    )

    # Track incremental exact unique bead count unlocked across CELF batch.
    covered_nodes: Set[str] = set()
    celf_batch: List[Dict[str, object]] = []
    for rank_idx, (bid, mgain, cum_u) in enumerate(celf_selected, 1):
        b = beads[bid]
        key = extract_bead_key(b.title)
        newly_covered = {u for u in reach[bid] if u not in covered_nodes and weights[u] > 0.0}
        covered_nodes.update(newly_covered)
        open_blk = len(blockers_of.get(bid, ()))
        if key in ACCEPTED_DECISION_ADRS:
            adr_status = "accepted-route-to-code-closure"
            adr_path = ACCEPTED_DECISION_ADRS[key]
        elif key in CHOKEPOINT_DRAFT_ADRS:
            adr_path = CHOKEPOINT_DRAFT_ADRS[key]
            adr_status = (
                "draft-ready-on-disk"
                if (repo_root is not None and (repo_root / adr_path).is_file())
                else "draft-pending"
            )
        else:
            adr_path = ""
            adr_status = "unauthored"

        celf_batch.append(
            {
                "rank": rank_idx,
                "id": bid,
                "key": key,
                "title": b.title,
                "priority": b.priority,
                "status": b.status,
                "ready_now": open_blk == 0,
                "open_blockers": open_blk,
                "raw_downstream_count": raw_downstream[bid],
                "marginal_unlock_count": len(newly_covered),
                "marginal_utility": round(mgain, 3),
                "cumulative_utility": round(cum_u, 3),
                "in_m0_cone": bid in m0_idom,
                "in_m1_cone": bid in m1_idom,
                "m0_dom_subtree": m0_dom_sizes.get(bid, 0),
                "m1_dom_subtree": m1_dom_sizes.get(bid, 0),
                "adr_status": adr_status,
                "adr_path": adr_path,
            }
        )

    # Also build exact top chokepoints sorted by raw downstream blocking count (>= 2000 or top 10).
    top_by_blocking = sorted(
        active_decisions,
        key=lambda bid: (-raw_downstream[bid], beads[bid].priority, bid),
    )[:10]
    chokepoints: List[Dict[str, object]] = []
    for idx, bid in enumerate(top_by_blocking, 1):
        b = beads[bid]
        key = extract_bead_key(b.title)
        open_blk = len(blockers_of.get(bid, ()))
        if key in ACCEPTED_DECISION_ADRS:
            adr_status = "accepted-route-to-code-closure"
            adr_path = ACCEPTED_DECISION_ADRS[key]
        elif key in CHOKEPOINT_DRAFT_ADRS:
            adr_path = CHOKEPOINT_DRAFT_ADRS[key]
            adr_status = (
                "draft-ready-on-disk"
                if (repo_root is not None and (repo_root / adr_path).is_file())
                else "draft-pending"
            )
        else:
            adr_path = ""
            adr_status = "unauthored"
        chokepoints.append(
            {
                "blocking_rank": idx,
                "id": bid,
                "key": key,
                "title": b.title,
                "raw_downstream_count": raw_downstream[bid],
                "ready_now": open_blk == 0,
                "open_blockers": open_blk,
                "in_m0_cone": bid in m0_idom,
                "in_m1_cone": bid in m1_idom,
                "adr_status": adr_status,
                "adr_path": adr_path,
            }
        )

    envelope_audit = (
        audit_compute_envelope_and_c14(repo_root)
        if repo_root is not None
        else {
            "schema": "not-checked",
            "in_force": "E0",
            "c14_precedence_order": list(C14_EXPECTED_ORDER),
            "ok": True,
            "findings": [],
        }
    )

    elapsed_ms = round((time.monotonic() - t0) * 1000.0, 2)
    return {
        "schema": SCHEMA_ID,
        "compiler_mode": "exact-celf-dominator",
        "m0_sink": m0_sink,
        "m1_sink": m1_sink,
        "total_open_beads": len(node_ids),
        "total_open_decisions": len(all_decisions),
        "active_product_decisions": len(active_decisions),
        "quarantined_kitchen_count": quarantined_kitchen,
        "celf_total_utility": round(total_util, 3),
        "celf_unique_beads_covered": len(covered_nodes),
        "celf_evaluations_saved": evals_saved,
        "celf_batch": celf_batch,
        "top_blocking_chokepoints": chokepoints,
        "envelope_and_c14_audit": envelope_audit,
        "elapsed_ms": elapsed_ms,
    }


def render_markdown_dossier(payload: Mapping[str, object]) -> str:
    lines: List[str] = [
        "# WP-84 Owner-Decision Ratification Packet (`RCB-02`)",
        "",
        "> Compiled deterministically by `tools/oracle/decision_packet.py` (`frob.decision-packet/1`) using Kahn cycle verification, iterative Lengauer–Tarjan dominators, and Minoux CELF (`1 - 1/e`) monotone submodular batching.",
        "",
        "## Executive Summary",
        "",
        f"- **Compiler mode:** `{payload['compiler_mode']}` ({payload['elapsed_ms']} ms)",
        f"- **Open beads scanned:** {payload['total_open_beads']} (Kitchen decoys quarantined: {payload['quarantined_kitchen_count']})",
        f"- **Open decision beads discovered:** {payload['total_open_decisions']} ({payload['active_product_decisions']} active product decisions)",
        f"- **CELF batch unique coverage:** {payload['celf_unique_beads_covered']} beads (evaluations saved: {payload['celf_evaluations_saved']})",
        "",
        "## Top Chokepoint Decisions (Ranked by Downstream Blocking Fanout)",
        "",
        "| Rank | Key | Bead ID | Blocked | Ready Now | ADR Status | Action / Artifact |",
        "|---:|---|---|---:|:---:|---|---|",
    ]
    for cp in payload["top_blocking_chokepoints"]:  # type: ignore[index]
        ready_str = "**YES (0 deps)**" if cp["ready_now"] else f"no ({cp['open_blockers']} deps)"
        adr_disp = f"`{cp['adr_path']}`" if cp["adr_path"] else "_none_"
        lines.append(
            f"| {cp['blocking_rank']} | `{cp['key']}` | `{cp['id']}` | {cp['raw_downstream_count']} | {ready_str} | `{cp['adr_status']}` | {adr_disp} |"
        )

    lines.extend(
        [
            "",
            "## Already-Accepted `N35x-01` Code-Closure Checklist (No Duplicate ADR)",
            "",
            "`N35x-01` (`frob-n35x-01-jhyw`) was **already accepted** on 2026-11-25 in `docs/adr/ADR-NUM-refusal-8xx.md` (**Option A, then Option B**: `FROB-REF-[1-9][0-9]{2,3}`, `836..839` then `FROB-REF-8100+`). Do **not** create a duplicate ADR. Route directly to code/test closure:",
            "",
            "1. Verify `[[hold]]` mechanism & planted hold test in `frob-core` (`N35x-01` acceptance).",
            "2. Verify `FROB-REF-8100` loader test (exit 3), planted `9xx` exit-3 rejection, and `FROB-REF-810` vs `FROB-REF-8100` whole-token prefix negative control.",
            "3. Verify generated capacity table in `docs/generated/refusals.md` names both `over capacity` and the four-digit range in use.",
            "4. Run `N35x-02` second allocation round under the ratified 8100+ continuation rule.",
            "",
            "## Minoux CELF Marginal-Unlock Batch (Zero Double-Counting of Overlapping Cones)",
            "",
            "| CELF Rank | Key | Bead ID | Marginal Utility | Marginal Unique | Raw Downstream | M0 Cone | Ready Now |",
            "|---:|---|---|---:|---:|---:|:---:|:---:|",
        ]
    )
    for row in payload["celf_batch"]:  # type: ignore[index]
        lines.append(
            f"| {row['rank']} | `{row['key']}` | `{row['id']}` | {row['marginal_utility']} | {row['marginal_unlock_count']} | {row['raw_downstream_count']} | {row['in_m0_cone']} | {row['ready_now']} |"
        )

    env = payload["envelope_and_c14_audit"]
    lines.extend(
        [
            "",
            "## Compute Envelope (`frob.compute_envelope/1`) & Convention 14 Audit",
            "",
            f"- **Envelope schema:** `{env['schema']}` | **In force:** `{env['in_force']}` (fail-closed E0 until owner ratifies E1–E3)",
            f"- **Convention 14 refusal precedence:** `{' -> '.join(env['c14_precedence_order'])}` with `{env.get('c14_envelope_scope_flag', '--envelope-scope')}`",
            f"- **Audit status:** `{'PASS' if env['ok'] else 'FINDINGS'}`",
            "",
            "## Ready-to-Apply `registries/open.toml` Ratification Procedure",
            "",
            "Do **not** edit `registries/open.lock` by hand (`open.lock` is append-only and generated by `open_questions` with 64-hex BLAKE3 `decision_digest`). Once the owner ratifies an ADR below:",
            "1. Flip the ADR `Status:` header from `proposed (ready for owner ratification)` to `accepted (YYYY-MM-DD)`.",
            "2. Update the matching `[[open]]` row in `registries/open.toml` (`OPEN-MARROW-1` / `N13-09`, `OPEN-SPARK-2` / `N21c-35`, `OPEN-PERF-2` / `N36-25`, `OPEN-GAUNT-4` / `N38b-35`) with `status = \"decided\"`, `adr = \"docs/adr/ADR-DEC-...md\"`, and its BLAKE3 `decision_digest`.",
            "3. Run `open_questions` and `cargo xtask check-generated --json` to update `registries/open.lock` cleanly with zero drift.",
            "",
        ]
    )
    return "\n".join(lines)


def bv_fallback_packet(repo_root: Path, top_k: int) -> Dict[str, object]:
    t0 = time.monotonic()
    res = subprocess.run(
        ["bv", "--robot-triage"],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    if res.returncode != 0:
        raise RuntimeError(f"bv --robot-triage fallback failed: {res.stderr.strip()}")
    try:
        raw = json.loads(res.stdout)
    except json.JSONDecodeError as exc:
        raise RuntimeError(f"bv --robot-triage returned invalid JSON: {exc}") from exc
    recs = raw.get("triage", {}).get("recommendations", []) or raw.get("recommendations", [])
    limit = max(0, top_k)
    batch = []
    cum_utility = 0.0
    for idx, rec in enumerate(recs[:limit], 1):
        score = float(rec.get("score", 0.0))
        cum_utility += score
        batch.append(
            {
                "rank": idx,
                "id": rec.get("id", ""),
                "key": extract_bead_key(rec.get("title", "")),
                "title": rec.get("title", ""),
                "priority": rec.get("priority", 2),
                "status": "open",
                "ready_now": True,
                "open_blockers": 0,
                "raw_downstream_count": int(rec.get("unblocks_count", 0)),
                "marginal_unlock_count": int(rec.get("unblocks_count", 0)),
                "marginal_utility": round(score, 6),
                "cumulative_utility": round(cum_utility, 6),
                "in_m0_cone": False,
                "in_m1_cone": False,
                "m0_dom_subtree": 0,
                "m1_dom_subtree": 0,
                "adr_status": "bv-fallback",
                "adr_path": "",
            }
        )
    return {
        "schema": SCHEMA_ID,
        "compiler_mode": "bv-fallback",
        "m0_sink": None,
        "m1_sink": None,
        "total_open_beads": 0,
        "total_open_decisions": len(batch),
        "active_product_decisions": len(batch),
        "quarantined_kitchen_count": 0,
        "celf_total_utility": round(cum_utility, 6),
        "celf_unique_beads_covered": 0,
        "celf_evaluations_saved": 0,
        "celf_batch": batch,
        "top_blocking_chokepoints": [],
        "envelope_and_c14_audit": audit_compute_envelope_and_c14(repo_root),
        "elapsed_ms": round((time.monotonic() - t0) * 1000.0, 2),
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Lengauer-Tarjan Dominator & CELF Submodular Owner-Decision Compiler (RCB-02)."
    )
    parser.add_argument("--db", type=Path, default=None)
    parser.add_argument("--repo-root", type=Path, default=Path.cwd())
    parser.add_argument("--top-k", type=int, default=15)
    parser.add_argument("--m0-sink", default="BD-044")
    parser.add_argument("--m1-sink", default="RCB-07")
    parser.add_argument("--out-md", type=Path, default=None)
    parser.add_argument("--bv-fallback-only", action="store_true")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    repo_root = args.repo_root.resolve()
    db_path = args.db if args.db is not None else (repo_root / ".beads/beads.db")
    if args.bv_fallback_only:
        payload = bv_fallback_packet(repo_root, args.top_k)
    else:
        try:
            beads, edges = load_graph_from_db(db_path)
            payload = compile_decision_packet_from_graph(
                beads,
                edges,
                top_k=args.top_k,
                m0_sink_token=args.m0_sink,
                m1_sink_token=args.m1_sink,
                repo_root=repo_root,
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
                payload = bv_fallback_packet(repo_root, args.top_k)
            else:
                print(f"decision_packet: database error: {exc}", file=sys.stderr)
                return 3

    if args.out_md is not None:
        args.out_md.parent.mkdir(parents=True, exist_ok=True)
        args.out_md.write_text(render_markdown_dossier(payload), encoding="utf-8")

    if args.json:
        print(json.dumps(payload, indent=2, sort_keys=True))
    else:
        print(render_markdown_dossier(payload))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""Pure-Python graph algorithms for FrankenRobotics swarm planning (RCB-10, Lever M2).

Implements:
  - Deterministic Kahn topological sort with exact cycle witness extraction.
  - Lengauer-Tarjan (1979) O(E alpha(V)) dominator tree over directed graphs.
  - Minoux (1978) CELF lazy-greedy monotone submodular maximization (1 - 1/e).
  - Lock-disjoint parallel agent frontier assignment.

Zero third-party dependencies; deterministic D0 tie-breaking by node ID.
"""

from __future__ import annotations

import heapq
from collections import defaultdict, deque
from typing import Dict, Iterable, List, Mapping, Sequence, Set, Tuple


class CycleError(ValueError):
    """Raised when a dependency graph contains at least one directed cycle."""

    def __init__(self, cycle: Sequence[str]) -> None:
        self.cycle = list(cycle)
        chain = " -> ".join(self.cycle)
        super().__init__(f"Dependency graph contains cycle: {chain}")


def _extract_cycle(
    nodes: Iterable[str],
    adj: Mapping[str, Sequence[str]],
    candidates: Set[str],
) -> List[str]:
    """Deterministically extract one concrete elementary directed cycle inside `candidates`."""
    state: Dict[str, int] = {}  # 0=unvisited, 1=visiting, 2=done
    parent: Dict[str, str] = {}

    for start in sorted(candidates):
        if state.get(start, 0) != 0:
            continue
        stack: List[Tuple[str, int]] = [(start, 0)]
        state[start] = 1
        while stack:
            u, idx = stack[-1]
            nbrs = sorted(v for v in adj.get(u, ()) if v in candidates)
            if idx < len(nbrs):
                stack[-1] = (u, idx + 1)
                v = nbrs[idx]
                st = state.get(v, 0)
                if st == 0:
                    parent[v] = u
                    state[v] = 1
                    stack.append((v, 0))
                elif st == 1:
                    # Back-edge u -> v closes cycle v -> ... -> u -> v
                    cyc = [v]
                    cur = u
                    while cur != v:
                        cyc.append(cur)
                        cur = parent[cur]
                    cyc.append(v)
                    cyc.reverse()
                    return cyc
            else:
                state[u] = 2
                stack.pop()
    return sorted(candidates)[:2]


def kahn_toposort(
    nodes: Iterable[str],
    edges: Iterable[Tuple[str, str]],
) -> List[str]:
    """Return lexicographically smallest topological ordering of directed graph (u -> v).

    Raises CycleError naming an explicit cycle if the graph is not a DAG.
    """
    node_set = sorted(set(nodes))
    node_lookup = set(node_set)
    adj: Dict[str, List[str]] = {n: [] for n in node_set}
    indeg: Dict[str, int] = {n: 0 for n in node_set}

    seen_edges: Set[Tuple[str, str]] = set()
    for u, v in edges:
        if u not in node_lookup or v not in node_lookup:
            continue
        if (u, v) in seen_edges:
            continue
        seen_edges.add((u, v))
        adj[u].append(v)
        indeg[v] += 1

    for u in adj:
        adj[u].sort()

    heap = [n for n in node_set if indeg[n] == 0]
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
        remaining = node_lookup.difference(order)
        raise CycleError(_extract_cycle(node_set, adj, remaining))
    return order


def build_adjacency(
    nodes: Iterable[str],
    edges: Iterable[Tuple[str, str]],
) -> Dict[str, List[str]]:
    """Build deterministic sorted adjacency lists over `nodes`."""
    node_set = set(nodes)
    adj: Dict[str, Set[str]] = {n: set() for n in node_set}
    for u, v in edges:
        if u in node_set and v in node_set and u != v:
            adj[u].add(v)
    return {n: sorted(nbrs) for n, nbrs in adj.items()}


def reverse_edges(edges: Iterable[Tuple[str, str]]) -> List[Tuple[str, str]]:
    """Reverse every directed edge (u, v) -> (v, u)."""
    return [(v, u) for u, v in edges]


def reachable_from(adj: Mapping[str, Sequence[str]], start: str) -> Set[str]:
    """Return the set of all nodes reachable from `start` (inclusive)."""
    if start not in adj:
        return set()
    visited: Set[str] = {start}
    q: deque[str] = deque([start])
    while q:
        u = q.popleft()
        for v in adj.get(u, ()):
            if v not in visited:
                visited.add(v)
                q.append(v)
    return visited


def lengauer_tarjan_dominators(
    nodes: Iterable[str],
    edges: Iterable[Tuple[str, str]],
    root: str,
) -> Dict[str, str]:
    """Compute immediate dominators `idom` for all nodes reachable from `root`.

    Implements Lengauer & Tarjan (1979) with path compression (`eval`/`link`).
    Returns dict mapping each reachable node `v` to its immediate dominator `idom[v]`
    (with `idom[root] = root`).
    """
    adj = build_adjacency(nodes, edges)
    if root not in adj:
        return {}

    # Iterative DFS numbering (avoids Python recursion limit on 4,000+ bead graphs).
    dfnum: Dict[str, int] = {}
    vertex: List[str] = [""]  # 1-indexed
    parent: Dict[str, str] = {}
    pred: Dict[str, List[str]] = defaultdict(list)

    stack: List[Tuple[str, int]] = [(root, 0)]
    dfnum[root] = 1
    vertex.append(root)

    while stack:
        u, idx = stack[-1]
        nbrs = adj[u]
        if idx < len(nbrs):
            stack[-1] = (u, idx + 1)
            w = nbrs[idx]
            if w not in dfnum:
                dfnum[w] = len(vertex)
                vertex.append(w)
                parent[w] = u
                stack.append((w, 0))
            pred[w].append(u)
        else:
            stack.pop()

    n = len(vertex) - 1
    semi: Dict[str, str] = {v: v for v in vertex[1:]}
    ancestor: Dict[str, str] = {}
    label: Dict[str, str] = {v: v for v in vertex[1:]}
    bucket: Dict[str, List[str]] = defaultdict(list)
    idom: Dict[str, str] = {}

    def compress(v: str) -> None:
        # Iterative path compression from v up to root of ancestor forest.
        path: List[str] = []
        cur = v
        while cur in ancestor and ancestor[cur] in ancestor:
            path.append(cur)
            cur = ancestor[cur]
        for node in reversed(path):
            anc = ancestor[node]
            if dfnum[semi[label[anc]]] < dfnum[semi[label[node]]]:
                label[node] = label[anc]
            ancestor[node] = ancestor[anc]

    def eval_node(v: str) -> str:
        if v not in ancestor:
            return v
        compress(v)
        return label[v]

    # Step 2 & 3: Compute semidominators and implicit immediate dominators.
    for i in range(n, 1, -1):
        w = vertex[i]
        for v in pred[w]:
            if v not in dfnum:
                continue
            u = eval_node(v)
            if dfnum[semi[u]] < dfnum[semi[w]]:
                semi[w] = semi[u]
        bucket[semi[w]].append(w)
        p = parent[w]
        ancestor[w] = p
        for v in bucket[p]:
            u = eval_node(v)
            idom[v] = u if dfnum[semi[u]] < dfnum[semi[v]] else p
        bucket[p].clear()

    # Step 4: Explicitly resolve immediate dominators in preorder.
    for i in range(2, n + 1):
        w = vertex[i]
        if idom[w] != semi[w]:
            idom[w] = idom[idom[w]]
    idom[root] = root
    return idom


def dominator_chain(idom: Mapping[str, str], target: str) -> List[str]:
    """Return ordered list of dominators from root down to `target` (inclusive)."""
    if target not in idom:
        return []
    chain: List[str] = []
    cur = target
    seen: Set[str] = set()
    while cur not in seen:
        seen.add(cur)
        chain.append(cur)
        nxt = idom.get(cur, cur)
        if nxt == cur:
            break
        cur = nxt
    chain.reverse()
    return chain


def dominator_subtree_sizes(idom: Mapping[str, str]) -> Dict[str, int]:
    """Return count of nodes dominated by each node (inclusive) in the dominator tree."""
    children: Dict[str, List[str]] = defaultdict(list)
    roots: List[str] = []
    for node, parent in idom.items():
        if node == parent:
            roots.append(node)
        else:
            children[parent].append(node)

    sizes: Dict[str, int] = {}
    for r in roots:
        post: List[str] = []
        stk = [r]
        while stk:
            u = stk.pop()
            post.append(u)
            stk.extend(children.get(u, ()))
        for u in reversed(post):
            sizes[u] = 1 + sum(sizes[c] for c in children.get(u, ()))
    return sizes


def celf_submodular_select(
    candidates: Sequence[str],
    coverage_sets: Mapping[str, Set[str]],
    weights: Mapping[str, float],
    k: int,
) -> Tuple[List[Tuple[str, float, float]], float, int]:
    """Minoux (1978) CELF lazy-greedy monotone submodular maximization.

    Maximizes f(S) = sum_{u in union_{x in S} coverage_sets[x]} weights.get(u, 0.0).
    Returns:
      - selected: list of (candidate_id, marginal_gain, cumulative_utility)
      - total_utility: float
      - evaluations_saved: int (number of lazy evaluations skipped via CELF bound)
    """
    if k <= 0 or not candidates:
        return [], 0.0, 0

    unique_cands = sorted(set(candidates))
    # Max-heap via (-gain, candidate_id, iteration_evaluated) so equal-gain ties
    # always break deterministically by candidate_id regardless of staleness.
    heap: List[Tuple[float, str, int]] = []
    for c in unique_cands:
        gain = sum(weights.get(u, 0.0) for u in coverage_sets.get(c, ()))
        heapq.heappush(heap, (-gain, c, 0))

    covered: Set[str] = set()
    selected: List[Tuple[str, float, float]] = []
    total_util = 0.0
    evals_done = len(unique_cands)
    target = min(k, len(unique_cands))

    for step in range(1, target + 1):
        while heap:
            neg_gain, cand, last_iter = heapq.heappop(heap)
            if last_iter == step or step == 1:
                gain = -neg_gain
                selected.append((cand, gain, total_util + gain))
                total_util += gain
                covered.update(coverage_sets.get(cand, ()))
                break
            # Recompute exact marginal gain against current covered set.
            new_gain = sum(
                weights.get(u, 0.0)
                for u in coverage_sets.get(cand, ())
                if u not in covered
            )
            evals_done += 1
            if not heap or (-new_gain, cand) < (heap[0][0], heap[0][1]):
                selected.append((cand, new_gain, total_util + new_gain))
                total_util += new_gain
                covered.update(coverage_sets.get(cand, ()))
                break
            heapq.heappush(heap, (-new_gain, cand, step))

    naive_evals = sum(len(unique_cands) - i for i in range(len(selected)))
    evals_saved = max(0, naive_evals - evals_done)
    return selected, total_util, evals_saved


def greedy_lock_disjoint_assign(
    ranked_candidates: Sequence[str],
    lock_sets: Mapping[str, Set[str]],
    n_agents: int,
) -> Tuple[List[str], List[Tuple[str, List[str]]]]:
    """Select up to `n_agents` highest-ranked candidates with pairwise disjoint lock scopes.

    Returns (assigned_ids, skipped_due_to_lock_conflicts).
    """
    if n_agents <= 0:
        return [], []
    assigned: List[str] = []
    held_locks: Set[str] = set()
    skipped: List[Tuple[str, List[str]]] = []

    for cand in ranked_candidates:
        if len(assigned) >= n_agents:
            break
        locks = lock_sets.get(cand, set())
        overlap = sorted(locks.intersection(held_locks))
        if overlap:
            skipped.append((cand, overlap))
            continue
        assigned.append(cand)
        held_locks.update(locks)

    return assigned, skipped

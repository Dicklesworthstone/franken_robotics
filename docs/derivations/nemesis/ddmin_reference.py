#!/usr/bin/env python3
"""Independent reference implementation of Zeller's ddmin + pair check for KA-663 (N26-KA).

Zero dependency on `frob-nemesis` or any workspace Rust crate. Reproduces every
pinned trace count in KA-663 (§26.7, §26.14):
  n =  8: {2} -> 4, {2,  7} -> 16, {1,  4,  8} -> 26
  n = 16: {2} -> 5, {2, 15} -> 23, {1,  8, 16} -> 41
  n = 32: {2} -> 6, {2, 31} -> 30, {1, 16, 32} -> 56
  order-dependence (a, c, d, e, b) with causes {a, b} or {c, d, e}:
    ddmin alone -> {c, d, e} in 15 distinct tests
    ddmin + 1/2-edit pair check -> {a, b} in 20 distinct tests
    12-edit 1/2-edit subset check upper bound -> 12 + C(12, 2) = 78
"""

from __future__ import annotations

import itertools
import json
import sys
from typing import Callable, Iterable, Sequence, TypeVar

T = TypeVar("T")


def split_chunks(items: Sequence[T], n: int) -> list[list[T]]:
    size = len(items)
    return [list(items[(i * size) // n : ((i + 1) * size) // n]) for i in range(n)]


def ddmin(items: Sequence[T], fails: Callable[[frozenset[T]], bool]) -> tuple[list[T], set[frozenset[T]]]:
    """Standard Zeller ddmin with distinct-subset memoization (does not count {} or full set unless tested)."""
    memo: dict[frozenset[T], bool] = {}

    def test(subset: Iterable[T]) -> bool:
        key = frozenset(subset)
        if key not in memo:
            memo[key] = fails(key)
        return memo[key]

    cur = list(items)
    n = 2
    while len(cur) >= 2:
        chunks = split_chunks(cur, n)
        reduced = False
        # 1. Try each subset chunk
        for ch in chunks:
            if test(ch):
                cur = ch
                n = 2
                reduced = True
                break
        if reduced:
            continue
        # 2. Try each complement (when n > 2; at n == 2 complements equal chunks)
        if n > 2:
            for idx in range(n):
                comp = [x for j, ch in enumerate(chunks) if j != idx for x in ch]
                if test(comp):
                    cur = comp
                    n = max(n - 1, 2)
                    reduced = True
                    break
        if reduced:
            continue
        if n < len(cur):
            n = min(len(cur), 2 * n)
        else:
            break
    return cur, set(memo.keys())


def ddmin_with_pair_check(
    items: Sequence[T], fails: Callable[[frozenset[T]], bool]
) -> tuple[list[T], set[frozenset[T]], list[T], set[frozenset[T]]]:
    """Run ddmin, then exhaustively check all 1- and 2-edit subsets (sharing memoized cache)."""
    res1, tested1 = ddmin(items, fails)
    tested_all = set(tested1)
    best = list(res1)
    if len(best) > 2:
        for k in (1, 2):
            first_match: list[T] | None = None
            for comb in itertools.combinations(items, k):
                key = frozenset(comb)
                tested_all.add(key)
                if first_match is None and fails(key):
                    first_match = list(comb)
            if first_match is not None and len(first_match) < len(best):
                best = first_match
    return res1, tested1, best, tested_all


def run_pinned_traces() -> dict[str, object]:
    planted_cases = []
    for n in (8, 16, 32):
        edits = list(range(1, n + 1))
        for cause in ([2], [2, n - 1], [1, n // 2, n]):
            cause_set = frozenset(cause)
            result, tested = ddmin(edits, lambda s, cs=cause_set: cs.issubset(s))
            planted_cases.append(
                {
                    "n": n,
                    "cause": cause,
                    "result": result,
                    "distinct_tests": len(tested),
                }
            )

    order = ["a", "c", "d", "e", "b"]
    c1 = frozenset({"a", "b"})
    c2 = frozenset({"c", "d", "e"})
    res_before, tested_before, res_after, tested_after = ddmin_with_pair_check(
        order, lambda s: c1.issubset(s) or c2.issubset(s)
    )
    pair_bound_12 = 12 + (12 * 11) // 2
    return {
        "planted_cases": planted_cases,
        "order_dependence": {
            "order": order,
            "before_pair_check": res_before,
            "distinct_tests_before": len(tested_before),
            "after_pair_check": res_after,
            "distinct_tests_after": len(tested_after),
        },
        "pair_check_bound_12": pair_bound_12,
    }


if __name__ == "__main__":
    out = run_pinned_traces()
    print(json.dumps(out, indent=2))
    if "--check" in sys.argv[1:]:
        expected_counts = [4, 16, 26, 5, 23, 41, 6, 30, 56]
        got_counts = [c["distinct_tests"] for c in out["planted_cases"]]
        assert got_counts == expected_counts, f"count mismatch: got {got_counts}, want {expected_counts}"
        for c in out["planted_cases"]:
            assert c["result"] == c["cause"], f"cause mismatch: {c}"
        od = out["order_dependence"]
        assert od["before_pair_check"] == ["c", "d", "e"], od
        assert od["distinct_tests_before"] == 15, od
        assert od["after_pair_check"] == ["a", "b"], od
        assert od["distinct_tests_after"] == 20, od
        assert out["pair_check_bound_12"] == 78, out

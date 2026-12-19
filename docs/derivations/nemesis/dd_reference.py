#!/usr/bin/env python3
"""Independent reference implementation of Zeller ddmin + pair check for KA-663 (N26-KA).

Zero dependency on frob-nemesis; deterministic D0 reference traces for §26.7 and
docs/derivations/nemesis/delta-debugging.md.
"""

from __future__ import annotations

from typing import Callable, Iterable, Sequence, TypeVar

T = TypeVar("T")


def ddmin(items: Sequence[T], pred: Callable[[tuple[T, ...]], bool]) -> tuple[list[T], list[tuple[T, ...]]]:
    cache: dict[tuple[T, ...], bool] = {}
    order: list[tuple[T, ...]] = []

    def test(sub: Iterable[T]) -> bool:
        key = tuple(sub)
        if key not in cache:
            cache[key] = bool(pred(key))
            order.append(key)
        return cache[key]

    cur = list(items)
    n = 2
    while len(cur) >= 2:
        q, r = divmod(len(cur), n)
        chunks, idx = [], 0
        for i in range(n):
            sz = q + (1 if i >= n - r else 0)
            chunks.append(cur[idx : idx + sz])
            idx += sz
        if any((cur := c) or True for c in chunks if test(c)):
            n = 2
            continue
        if n > 2:
            comps = [[x for j, ch in enumerate(chunks) if j != i for x in ch] for i in range(n)]
            if any((cur := comp) or True for comp in comps if test(comp)):
                n = max(n - 1, 2)
                continue
        if n == len(cur):
            break
        n = min(len(cur), 2 * n)
    return cur, order


def ddmin_with_pair_check(
    items: Sequence[T], pred: Callable[[tuple[T, ...]], bool]
) -> tuple[list[T], list[T], list[tuple[T, ...]]]:
    dd_res, order = ddmin(items, pred)
    cache = {k: bool(pred(k)) for k in order}

    def test(sub: Sequence[T]) -> bool:
        key = tuple(sub)
        if key not in cache:
            cache[key] = bool(pred(key))
            order.append(key)
        return cache[key]

    best = list(dd_res)
    if len(items) <= 12:
        for i in range(len(items)):
            if test([items[i]]) and 1 < len(best):
                best = [items[i]]
        for i in range(len(items)):
            for j in range(i + 1, len(items)):
                if test([items[i], items[j]]) and 2 < len(best):
                    best = [items[i], items[j]]
    return dd_res, best, order


def main() -> None:
    for n in (8, 16, 32):
        edits = list(range(1, n + 1))
        targets = [{2}, {2, n - 1}, {1, n // 2, n}]
        counts = []
        for t in targets:
            res, order = ddmin(edits, lambda s, tgt=t: tgt.issubset(s))
            assert set(res) == t, (n, t, res)
            counts.append(len(order))
        print(f"n={n}: counts={counts}")
    items = ["a", "c", "d", "e", "b"]
    pred = lambda s: {"a", "b"}.issubset(s) or {"c", "d", "e"}.issubset(s)
    dd_only, dd_trace = ddmin(items, pred)
    dd_res, pair_res, full_trace = ddmin_with_pair_check(items, pred)
    assert dd_only == dd_res == ["c", "d", "e"] and len(dd_trace) == 15
    assert pair_res == ["a", "b"] and len(full_trace) == 20
    print(f"order-dep-ddmin: result={''.join(dd_only)} distinct={len(dd_trace)} trace={','.join(''.join(x) for x in dd_trace)}")
    print(f"order-dep-pair-check: result={''.join(pair_res)} distinct={len(full_trace)}")
    print(f"pair-check-bound-n12: {12 + 12 * 11 // 2}")


if __name__ == "__main__":
    main()

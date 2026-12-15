+++
[[row]]
id = "KA-764"
tests = [
  "known_answers_tether::ka_764_frontier_pagination (N32-KA)",
  "frobd::paginate::ka_764_pinned_cursor (N32a-10, BD-211)",
]
carrier = "N32a-10, BD-211"
+++

# KA-764 — Frontier-Pinned Keyset Pagination With Equal Timestamps

- **Section:** §32.8.1 (Appendix M.31)
- **Owner gate:** `GATE-TETHER-06`
- **Tier / site:** `G4 · daemon` (simulated under deterministic simulation runtime with fake device; running daemon at M2)
- **Tolerance:** `exact`
- **Label:** `DESIGN`
- **Due:** `M1`
- **Negative control:** Offset pagination returns `{2, 3}`, repeating row 2 (`CX-346`); a time-only cursor skips the second sample at `t = 2` (`CX-347`).

## Derivation

Each page query pins a committed frontier sequence `frontier_seq` and orders rows by the total key `(instant, world_address, channel, sample_index)`, selecting rows with `commit_seq <= frontier_seq` and `order_key > cursor.last_key`.

- Snapshot before page 1 contains committed rows at $t \in \{1, 2, 3, 4\}$ (`commit_seq <= F`), page size 2. Page 1 returns $\{1, 2\}$ and emits cursor `(frontier_seq = F, last_key = key(2))`.
- A concurrent append at $t = 1.5$ commits with `commit_seq = F + 1 > F`. It is invisible to the pinned snapshot, so page 2 returns $\{3, 4\}$ with zero repeats and zero skips (whereas offset pagination with `OFFSET 2` shifts to $\{2, 3\}$, repeating row 2: `CX-346`).
- When two worlds both have a sample at $t = 2$, the tie-breaker `(world_address, channel, sample_index)` strictly orders `(2, w0, ...)` before `(2, w1, ...)`, so neither is skipped (whereas a time-only predicate `t > 2` skips `(2, w1, ...)`: `CX-347`).

```python
# (t, world, ch, idx, commit_seq)
rows = [
    (1.0, 0, 0, 0, 1),
    (2.0, 0, 0, 0, 2),
    (3.0, 0, 0, 0, 3),
    (4.0, 0, 0, 0, 4),
]
frontier = 4
p1 = [r for r in sorted(rows) if r[4] <= frontier][:2]
rows.append((1.5, 0, 0, 0, 5))  # concurrent commit after frontier
last_key = p1[-1][:4]
p2 = [r for r in sorted(rows) if r[4] <= frontier and r[:4] > last_key][:2]
assert [r[0] for r in p1] == [1.0, 2.0]
assert [r[0] for r in p2] == [3.0, 4.0]

# Negative control CX-346: offset pagination repeats t=2.0
p2_offset = sorted(rows)[2:4]
assert [r[0] for r in p2_offset] == [2.0, 3.0]

# Tie-breaker check vs CX-347 time-only cursor
tied = [(2.0, 0, 0, 0, 1), (2.0, 1, 0, 0, 2)]
k0 = tied[0][:4]
rem_full = [r for r in tied if r[:4] > k0]
rem_time_only = [r for r in tied if r[0] > 2.0]
assert len(rem_full) == 1 and len(rem_time_only) == 0
print("KA-764 p2=[3.0,4.0] cx346_offset=[2.0,3.0] cx347_time_only_rem=0")
```

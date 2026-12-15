+++
[[row]]
id = "KA-765"
tests = [
  "known_answers_tether::ka_765_chunk_partition (N32-KA)",
  "frobd::chunks::ka_765_partition_and_episode_key (N32a-08, N32a-18)",
]
carrier = "N32a-08, N32a-18"
+++

# KA-765 — Fixed Chunk Partition and Episode-Scoped Chunk Keys

- **Section:** §32.10 (Appendix M.31)
- **Owner gate:** `GATE-TETHER-08`
- **Tier / site:** `G4 · daemon` (simulated under deterministic simulation runtime with fake device; running daemon at M2)
- **Tolerance:** `exact`
- **Label:** `DESIGN`
- **Due:** `M1`
- **Negative control:** Range-keyed chunks: both ranges commit (`CX-349`). A `(world, tick)` key: the second episode overwrites the first (`CX-350`).

## Derivation

Every chunk is keyed by `(world, episode, chunk_index)` with fixed tick extent $[k\cdot C, (k + 1)\cdot C)$ for chunk size $C$.
- If a retried shard attempts overlapping ranges `[0, 100)` and `[50, 150)` with $C = 50$, the partition decomposes them into canonical chunk indices `0:[0,50)`, `1:[50,100)`, `2:[100,150)`. Chunk `1` carries the same key `(w, ep, 1)`: identical bytes return the original receipt (duplicate) and differing bytes return a typed conflict (`FROB-REF-810`). Under range-keyed chunks (`CX-349`), `(0, 100)` and `(50, 150)` are distinct keys and both commit, duplicating `[50, 100)`.
- When a reset starts episode `ep = 1` reusing `tick = 0`, key `(w, 1, 0)` is distinct from `(w, 0, 0)`, so episode 1 never overwrites episode 0 (unlike a `(world, tick)` key, `CX-350`).

```python
C = 50
committed = {}

def commit_chunk(world, episode, chunk_idx, payload):
    key = (world, episode, chunk_idx)
    if key in committed:
        if committed[key] == payload:
            return "duplicate-receipt"
        return "FROB-REF-810"
    committed[key] = payload
    return "committed"

assert commit_chunk(0, 0, 0, b"c0") == "committed"
assert commit_chunk(0, 0, 1, b"c1") == "committed"
assert commit_chunk(0, 0, 1, b"c1") == "duplicate-receipt"
assert commit_chunk(0, 0, 1, b"c1-bad") == "FROB-REF-810"
assert commit_chunk(0, 1, 0, b"ep1-c0") == "committed"
assert committed[(0, 0, 0)] == b"c0" and committed[(0, 1, 0)] == b"ep1-c0"
print("KA-765 fixed_partition=True conflict=FROB-REF-810 episode_isolated=True")
```

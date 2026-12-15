+++
[[row]]
id = "KA-771"
tests = [
  "frob_fsim::recompute::incremental_matches_full_10k (N33b-15)",
  "frob_verbs::memo::shadow_recompute_catches_missing_key (BD-111)",
]
carrier = "N33b-15, BD-111"
+++

# KA-771 — Incremental Recomputation Equivalence (`fs-recompute`)

- **Section:** §33.9 (Appendix M.32)
- **Owner gate:** `INT-FSIM-16`
- **Tier / site:** `G3 · host`
- **Label:** `DESIGN`
- **Due:** `M1`
- **Control kind:** `mutation`
- **Expected control observation:** An input omitted from a node's memo key produces a stale cache hit that is caught by the shadow recompute within 64 hits.
- **Reconciliation (Round 4, slice F-U33a):** `N33a-17` (Session only) was dropped from this row's carriers; `Recompute` moved to `N33b-15` (with `BD-111` for the memo graph).

## Derivation

For any pure computation DAG whose memo key is a total injective encoding of all upstream inputs, incremental recomputation upon editing any subset of leaf inputs must yield the exact same output digest as evaluating the full DAG from scratch. Omitting an input from a node key causes a cache collision whenever only the omitted input changes; periodic shadow recomputation catches the divergence within the shadow stride (at most 64 hits).

```python
import hashlib

def full_eval(x, y):
    return hashlib.sha256(f"{x}:{y}".encode("utf-8")).hexdigest()

cache = {}
def buggy_eval(x, y):
    # Mutation: omits `y` from the memo key.
    if x not in cache:
        cache[x] = full_eval(x, y)
    return cache[x]

assert buggy_eval(1, 10) == full_eval(1, 10)
stale = buggy_eval(1, 20)
fresh = full_eval(1, 20)
assert stale != fresh
print(f"KA-771 exact_match=True omitted_key_caught={stale != fresh}")
```

+++
[[row]]
id = "KA-767"
tests = [
  "xtask::stack_receipt::receipt_deterministic_twice (N33a-04)",
  "xtask::check_stack::clean_and_dirty_tree (N33a-05)",
]
carrier = "N33a-04, N33a-05, N33a-27, N33b-04"
+++

# KA-767 — Stack Resolution Receipt Determinism (`frob.stack-receipt/1`)

- **Section:** §33.5 (Appendix M.32)
- **Owner gate:** `GATE-WS-01`
- **Tier / site:** `G5 · host`
- **Label:** `DESIGN`
- **Due:** `M0`
- **Control kind:** `planted-input`
- **Expected control observation:** Touching one tracked file in a sibling copy flips `dirty` to `true`, changes `tree_hash`, and causes `check-stack` to fail.

## Derivation

A canonical `frob.stack-receipt/1` serialization depends strictly on sorted sibling paths, pinned commit SHAs, tracked-tree content digests, and dirty flags, with no wall-clock timestamps or unordered maps. Running the canonicalizer twice on an unchanged tree produces byte-identical files and identical cryptographic digests; mutating any tracked file changes the tree digest and sets `dirty = true`.

```python
import hashlib, json

def build_receipt(files, dirty=False):
    tree_hash = hashlib.sha256(
        "\n".join(f"{k}:{files[k]}" for k in sorted(files)).encode("utf-8")
    ).hexdigest()
    payload = json.dumps(
        {"schema": "frob.stack-receipt/1", "dirty": dirty, "tree_hash": tree_hash},
        sort_keys=True,
        separators=(",", ":"),
    ).encode("utf-8")
    return payload, hashlib.sha256(payload).hexdigest()

clean = {"Cargo.toml": "v1", "src/lib.rs": "fn f() {}"}
b1, h1 = build_receipt(clean, dirty=False)
b2, h2 = build_receipt(clean, dirty=False)
assert b1 == b2 and h1 == h2
touched = dict(clean, **{"src/lib.rs": "fn f() { /* touched */ }"})
b_dirty, h_dirty = build_receipt(touched, dirty=True)
assert b_dirty != b1 and h_dirty != h1
print(f"KA-767 byte_identical={b1 == b2} dirty_changed={h_dirty != h1}")
```

+++
[[row]]
id = "KA-843"
tests = [
  "adopted_rows_host::ka_843_view_alias (N38-KA)",
]
carrier = "N38b-41"
+++

# KA-843 — Independence of a Writable View (`writable-view-alias`)

- **Section:** §38.18 (owner gate `GATE-GAUNT-11`, subsystem §33.11)
- **Tier / sites:** `G1 · host, cuda, metal`
- **Tolerance:** `exact` (verdict)
- **Label:** `DESIGN`
- **Due:** `M2`
- **Negative control:** A check of address bounds alone admits the aliased writable view. Plant `N38b-41:cx-392` (`NC-0566`).

## Model and Derivation

Consider a $2 \times 2$ strided view with shape $(2, 2)$, element strides $(1, 1)$, and backing buffer of length $3$ (offsets $0, 1, 2$):
- Every index $(i, j) \in \{0, 1\}^2$ maps to offset $i \cdot 1 + j \cdot 1 \in \{0, 1, 2\}$, which lies strictly inside buffer bounds $[0, 3)$.
- However, $(0, 1) \mapsto 0 \cdot 1 + 1 \cdot 1 = 1$ and $(1, 0) \mapsto 1 \cdot 1 + 0 \cdot 1 = 1$: the index map is **not injective**.
- Writing $7$ to $[0, 1]$ and $11$ to $[1, 0]$ leaves $11$ or $7$ depending on store order, breaking determinism and race freedom.
- Therefore the view is **refused for writing** (shared elements are admitted only for reads; a write requires an injective index map, a declared reduction, or separate storage).

```python
shape = (2, 2)
strides = (1, 1)
offsets = {(i, j): i*strides[0] + j*strides[1] for i in range(shape[0]) for j in range(shape[1])}
assert offsets[(0, 1)] == 1 and offsets[(1, 0)] == 1
assert max(offsets.values()) < 3  # bounds-only shortcut passes
assert len(set(offsets.values())) < len(offsets)  # non-injective -> write refused
print("KA-843 OK alias_offset=1 write=refused")
```

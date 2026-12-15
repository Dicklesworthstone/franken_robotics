+++
[[row]]
id = "KA-777"
tests = [
  "frob_conformance::numpy::stride_conversion_and_negative_view (BD-036)",
]
carrier = "BD-036, N33a-28"
+++

# KA-777 — Byte-to-Element Stride Conversion and Negative-Stride Views (`INT-FNP-02`)

- **Section:** §33.11 row 3 (Appendix M.32)
- **Owner gate:** `INT-FNP-02`
- **Tier / site:** `G1 · host`
- **Label:** `DESIGN`
- **Due:** `M0`
- **Control kind:** `mutation`
- **Expected control observation (FACT to recheck at pinned sibling commit):** Copying byte strides `(8, 4)` verbatim as element strides over a 16-element `f32` buffer addresses element `1*8 + 1*4 = 12` (in bounds, silent corruption with no fault) instead of element `1*2 + 1*1 = 3`.

## Derivation

For a contiguous $2 \times 2$ single-precision (`itemsize = 4` bytes) view:
- Byte strides are `(8, 4)` bytes; dividing by `itemsize = 4` yields element strides `(2, 1)`.
- Row-major indices `(i, j)` map to element offsets `2*i + 1*j`: `(0,0)->0`, `(0,1)->1`, `(1,0)->2`, `(1,1)->3`.
- Second view: byte origin `4` (element origin `1`) with byte strides `(8, -4)` (element strides `(2, -1)`). Enumerating `(i, j)` in row-major order gives `1 + 2*i - j`: `(0,0)->1`, `(0,1)->0`, `(1,0)->3`, `(1,1)->2`, i.e., the tuple `(1, 0, 3, 2)`. Under a zero-copy contract, negative strides are refused with `FROB-REF-617`; otherwise the view is materialized with the copy charged to the caller.

```python
itemsize = 4
byte_strides = (8, 4)
elem_strides = tuple(s // itemsize for s in byte_strides)
assert elem_strides == (2, 1)
view1 = [i * elem_strides[0] + j * elem_strides[1] for i in range(2) for j in range(2)]
assert view1 == [0, 1, 2, 3]
idx_1_1 = 1 * elem_strides[0] + 1 * elem_strides[1]
assert idx_1_1 == 3

neg_origin_elem = 4 // itemsize
neg_elem_strides = tuple(s // itemsize for s in (8, -4))
view2 = tuple(neg_origin_elem + i * neg_elem_strides[0] + j * neg_elem_strides[1] for i in range(2) for j in range(2))
assert view2 == (1, 0, 3, 2)

# Control: verbatim byte strides used as element strides address element 12.
buggy_idx_1_1 = 1 * byte_strides[0] + 1 * byte_strides[1]
assert buggy_idx_1_1 == 12
print(f"KA-777 idx_1_1={idx_1_1} view2={view2} buggy_idx_1_1={buggy_idx_1_1}")
```

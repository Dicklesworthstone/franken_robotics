+++
[[row]]
id = "KA-551"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_arithmetic_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_padding_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_owner_cells", "scene_dense_brick_directory (BD-164)", "habitat_brick_directory_budget (N19c-16)", "spark_rejected_brick_side_16 (N21c-26)"]
carrier = "BD-164, N19c-16, N21c-26"
+++

# Dense Brick Directory Size ($8^3$-Voxel Bricks, 4-Byte Slots) (`spark-dense-brick-directory`, KA-551)

- **Authority:** §21.20, Appendix M.20, `N21-KA` Notes 4 and 6.
- **Classification:** `DESIGN arithmetic`.

## Exact Rational Derivation

Each brick spans $8$ voxels per axis, so at voxel pitch $v$ a brick covers $b = 8v$ per axis; each slot occupies $4\text{ bytes}$:

1. **$10 \times 10 \times 3\text{ m}$ interior at $v = 2\text{ cm}$ ($b = 0.16\text{ m}$):**
   - Grid dimensions: $\lceil 10 / 0.16 \rceil = 63$, $\lceil 10 / 0.16 \rceil = 63$, $\lceil 3 / 0.16 \rceil = 19$.
   - Slots: $63 \times 63 \times 19 = 75{,}411$.
   - Bytes: $75{,}411 \times 4 = 301{,}644\text{ B} \approx 0.30\text{ MB}$ (`0.3 MB`).
2. **$60 \times 40 \times 8\text{ m}$ warehouse at $v = 4\text{ cm}$ ($b = 0.32\text{ m}$):**
   - Grid dimensions: $\lceil 60 / 0.32 \rceil = 188$, $\lceil 40 / 0.32 \rceil = 125$, $\lceil 8 / 0.32 \rceil = 25$.
   - Slots: $188 \times 125 \times 25 = 587{,}500$.
   - Bytes: $587{,}500 \times 4 = 2{,}350{,}000\text{ B} = 2.35\text{ MB}$ (`2.3 MB`).
3. **$60 \times 40 \times 8\text{ m}$ warehouse at $v = 2\text{ cm}$ ($b = 0.16\text{ m}$):**
   - Grid dimensions: $\lceil 60 / 0.16 \rceil = 375$, $\lceil 40 / 0.16 \rceil = 250$, $\lceil 8 / 0.16 \rceil = 50$.
   - Slots: $375 \times 250 \times 50 = 4{,}687{,}500$.
   - Bytes: $4{,}687{,}500 \times 4 = 18{,}750{,}000\text{ B} = 18.75\text{ MB}$ (`18.8 MB`).
4. Directory overhead fraction: $4\text{ B}$ per $8^3 = 512$ voxels (e.g. $\ge 512\text{ B}$ at 1 byte/voxel or $2048\text{ B}$ at 4 bytes/voxel), strictly under $1.5\%$ of the indexed scene.

## Negative control (owner-set, Note 4)

`(set: N21c-26)`: replacing brick side $8$ with $16$ shrinks the grid counts by $\approx 8\times$ and must fail the slot-count assertion.

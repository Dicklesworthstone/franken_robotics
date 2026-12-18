+++
[[row]]
id = "KA-790"
tests = ["frob-conformance::num_known_answers::ka_790_centred_offset_exact (N35-30)", "frob-kernels::anchor::ka_790_centred_cell_offset_unchanged (N21b-37)"]
carrier = "N35-30, N21b-37, BD-157, BD-179"
pending = "N35-30"
+++

# Centred Cell-Offset Convention (`num-anchored-offset`, KA-790)

- **Authority:** §35.8, §35.14, Appendix M.34, `N35-KA`, `OPEN-NUM-3`.
- **Owner:** `GATE-SPARK-05` (M2).
- **Classification:** `DESIGN`.

## Derivation

With cell side `8 m` and centred offsets in `[-4, 4) m`, the small negative offset `-2^-25 m` already lies inside `[-4, 4) m`, so no cell shift is applied and the `f32` value `-2^-25` (`0xB3000000`) is preserved bit-for-bit.

## Negative control

Under the uncentred `[0, 8) m` convention, wrapping `-2^-25` into `[0, 8)` adds `8.0_f32`. In the binade `[4, 8)`, binary32 spacing is `2^(2-23) = 2^-21`, which is `16` times larger than `2^-25`; rounding to nearest even gives `8.0_f32` (`0x41000000`), losing the offset and placing the point on the closed upper boundary outside `[0, 8)`.

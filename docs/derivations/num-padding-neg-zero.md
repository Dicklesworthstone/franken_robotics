+++
[[row]]
id = "KA-786"
tests = ["frob-kernels::padding::ka_786_neg_zero_sum_padding_bit_exact (N35-13)", "frob-conformance::batch_composition::ka_786_neg_zero_across_capacities (BD-181)"]
carrier = "N35-13, N35-15, BD-181, N35-17"
pending = "N35-13"
+++

# Signed-Zero Padding Identity for Sums (`num-padding-neg-zero`, KA-786)

- **Authority:** §35.5, §35.14, Appendix M.34, `N35-KA`.
- **Owner:** `GATE-SPARK-15` (M2); carries `INV-NUM-02`.
- **Classification:** `DESIGN`.

## Derivation

In IEEE-754 binary32 (`roundTiesToEven`), `(-0.0_f32) + (-0.0_f32) = -0.0_f32` (`0x80000000`), whereas `(-0.0_f32) + (+0.0_f32) = +0.0_f32` (`0x00000000`). Thus `-0.0` (`0x80000000`) is the unique additive identity for IEEE-754 summation that preserves signed zero bit-for-bit. Trailing padding lanes therefore hold `-0.0` (`0x80000000`) for sums (`INV-NUM-02`), keeping the reduced pattern `0x80000000` invariant across any two bucket capacities.

## Negative control

Padding inactive lanes with `+0.0` turns `(-0.0) + (+0.0)` into `+0.0` (`0x00000000`); the numeric values compare equal (`-0.0 == +0.0`), while the bit patterns differ (`0x80000000 != 0x00000000`).

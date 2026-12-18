+++
[[row]]
id = "KA-800"
tests = ["frob-core::hist::tests::bin14_known_values (N35-21)", "frob-core::hist::tests::histogram_order_invariant (N35-21)", "frob-core::hist::tests::two_centroid_sketch_depends_on_order (N35-21)"]
carrier = "N35-21, N29a-13"
+++

# Order-Independent Integer Histograms (`num-histogram-bin14`, KA-800)

- **Authority:** §35.7, §35.14, Appendix M.34, `N35-KA`, `N35-21`.
- **Owner:** empty (no gate cited at plan time; executed by `N35-21` and `N29a-13`).
- **Classification:** `DESIGN`.

## Derivation

Defining the 14-bit bin index as `bin14(x) = x.to_bits() >> 18` keeps the sign bit, all 8 exponent bits, and the top 5 mantissa bits of an IEEE-754 `f32`:

- `0.0_f32`: `0x00000000 >> 18 = 0`
- `3.0_f32`: `0x40400000 >> 18 = 4,112`
- `5.0_f32`: `0x40A00000 >> 18 = 4,136`
- `9.0_f32`: `0x41100000 >> 18 = 4,164`

With 5 retained mantissa bits, the relative width of any positive normal bin is at most `2^-5 = 1/32 = 3.125%` (printed "at most 3.2%"). Because bin counts are exact integers and merging is integer addition, every permutation of `{0, 3, 5, 9}` produces the identical histogram.

## Negative control

A closest-pair two-centroid sketch depends on insertion order: inserting `0, 3, 5, 9` merges `0, 3, 5` into `(8/3, weight 3)` plus `(9, weight 1)`, whereas inserting `0, 9, 5, 3` produces `(1.5, weight 2)` plus `(7, weight 2)`.

+++
[[row]]
id = "KA-791"
tests = ["frob-conformance::num_known_answers::ka_791_sterbenz_reanchoring_exhaustive (N35-30)", "frob-kernels::anchor::ka_791_reanchor_exact_two_binades (N21b-37)"]
carrier = "N35-30, N21b-37, BD-157, BD-179"
pending = "N35-30"
+++

# Exact Re-Anchoring by Sterbenz's Lemma (`num-reanchoring-sterbenz`, KA-791)

- **Authority:** §35.8, §35.13, Appendix M.34, `N35-KA`, `PO-NUM-01`.
- **Owner:** `PO-NUM-01` (M2; carried by `GATE-SPARK-05` / `BD-179`).
- **Classification:** `DESIGN`.

## Derivation

By Sterbenz's lemma, if `y/2 <= x <= 2*y` for floating-point numbers `x, y > 0`, then `x - y` is exact with zero rounding error. Taking `y = 8.0_f32` gives `4.0 <= |x| <= 16.0`: subtracting `8.0` for positive `x` (or adding `8.0` for negative `x`) is exact over every `f32` in the two binades `[4, 8)` and `[8, 16)` in both signs. Each binary32 binade has `2^23` values, so two binades across two signs span `2 * 2 * 2^23 = 2^25 = 33,554,432` values (plus the endpoints `+-16.0`, which also subtract `+-8.0` exactly to `+-8.0`).

## Negative control

Set by `N35-KA`: applying the uncentred `[0, 8)` shift of `KA-790` inside the re-anchoring routine fails exactness on small negative offsets (e.g. `-2^-25 + 8.0 = 8.0`, pattern `0x41000000`) and must be caught at `GATE-SPARK-05`.

+++
[[row]]
id = "KA-804"
tests = ["frob-core::det_class::ka_804_weakest_class_and_no_upward_conversion (N35-01)"]
carrier = "N35-01, N35-02"
pending = "N35-01"
+++

# Determinism-Class Lattice and Monotonicity (`num-detclass-lattice`, KA-804)

- **Authority:** §35.1, §35.13, Appendix M.34, `N35-KA`, `INV-NUM-06`.
- **Owner:** `INV-NUM-06` (M1; `N35-01` developer-level compile-fail test from M0).
- **Classification:** `DESIGN`.

## Derivation

The determinism classes form a total order `D0 > D1 > D2 > D3 > D4`. Combining any set of kernels, placements, profiles, and inputs yields the meet (weakest class) among all contributors (`INV-NUM-06`), and Rust's type system admits no upward conversion (e.g., `D3 -> D2` or `D4 -> D3`) without compilation failure.

## Negative control

None stated at plan time; remains `obligation: control` until `N35-01` registers its control: a planted `From<D3> for D2` implementation must fail the build check.

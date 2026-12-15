+++
[[row]]
id = "KA-552"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_arithmetic_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_owner_cells", "spark_chol_op_counts (BD-156)", "chol_op_counts (N21c-25)"]
carrier = "BD-156, N21c-25"
+++

# Dense Cholesky Operation Count and Iterative-Refinement Ratio (`spark-cholesky-ops`, KA-552)

- **Authority:** §21.20, Appendix M.20, `N21-KA` Notes 4 and 6.
- **Classification:** `DESIGN arithmetic`.
- **Printed value note:** `printed = "14,292"` (rounded integer of exact $35^3/3 = 42{,}875/3 = 14{,}291.\overline{6} \approx 14{,}291.67$).

## Exact Rational Derivation

1. Leading operation count of dense Cholesky factorization is $n^3/3$:
   - $n = 18$: $18^3 / 3 = 5{,}832 / 3 = 1{,}944$ (exact integer).
   - $n = 35$: $35^3 / 3 = 42{,}875 / 3 = 14{,}291.\overline{6} \approx 14{,}291.67$ (printed `14,292`).
2. Each iterative-refinement step costs $\approx 3n^2$ operations; $k$ steps relative to $n^3/3$ cost ratio
   $$\frac{k \cdot 3n^2}{n^3 / 3} = \frac{9k}{n}.$$
   - At $n = 27, k = 7$: $9 \cdot 7 / 27 = 63 / 27 = 7/3 \approx 2.333$ (printed `2.3`).
   - At $n = 35, k = 6$: $9 \cdot 6 / 35 = 54 / 35 \approx 1.543$ (printed `1.5`).

## Negative control (owner-set, Note 4)

`(set: N21c-25)`: substituting an operation count of $n^3/6$ fails `chol_op_counts`.

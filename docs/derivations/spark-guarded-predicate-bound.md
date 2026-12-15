+++
[[row]]
id = "KA-531"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_arithmetic_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_fields_present", "kir_guarded_predicate_error_bound (BD-053)"]
carrier = "BD-053"
+++

# Guarded Predicate Rounding Error Bound `PO-SPARK-02` (`spark-guarded-predicate-bound`, KA-531)

- **Authority:** §21.8, §21.22, Appendix M.20, `N21-KA` Notes 2, 3, and 6.
- **Classification:** `DESIGN arithmetic`.

## Derivation

For the guarded predicate residual $\hat{r} = \operatorname{fl}(\operatorname{fl}(\operatorname{fl}(U) + \tfrac{1}{2}) - 4\operatorname{fl}(\varepsilon))$ evaluated near the tie $r = (U + \tfrac{1}{2}) - 4\varepsilon = 0$:

1. Converting $U \in [\tfrac{1}{2}, 1]$ to `f32` contributes at most $\tfrac{1}{2}\operatorname{ulp}(\tfrac{1}{2}) = 2^{-25}$ (or $2^{-24}$ at $U \ge 1$); adding $\tfrac{1}{2}$ produces $s \in [1, \tfrac{3}{2}]$ with rounding error at most $\tfrac{1}{2}\operatorname{ulp}(1) = 2^{-24}$; converting $4\varepsilon \approx s$ contributes at most $2^{-24}$.
2. By Sterbenz's lemma, when $\tfrac{1}{2} \le \frac{4\operatorname{fl}(\varepsilon)}{\operatorname{fl}(\operatorname{fl}(U)+\frac{1}{2})} \le 2$, the final subtraction is exact.
3. Summing the conversion and addition bounds yields
   $$|\hat{r} - r| \le 2^{-25} + 2^{-24} + 2^{-24} = 5 \cdot 2^{-25} < 16 \cdot 2^{-25} = 2^{-21}.$$
4. Consequently, whenever $|\hat{r}| > \varepsilon_{\text{defer}} = 2^{-21}$, $\operatorname{sign}(\hat{r}) = \operatorname{sign}(r)$ strictly (`PO-SPARK-02`).

## Reconciliation Note 3 (link to `PILOT-PT-15`)

KA-529 to KA-531 rest on the boundary-classifier setup of `PILOT-PT-15` (a one-inequality boundary classifier on a $2^{-28}$ grid). While KA-529 and KA-530 carry the `FACT` pilot counts (requiring reproduction at `GATE-SPARK-08`), KA-531's inequality $5 \cdot 2^{-25} < 2^{-21}$ is exact `DESIGN` arithmetic checked exhaustively on the boundary corpus by `BD-053`.

## Negative control

Added by this registry (Note 2, `DESIGN`): a mutated bound scaled by $\tfrac{1}{2}$ must be rejected by the exhaustive check.

+++
[[row]]
id = "KA-526"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_f32_rows_recompute", "spark_probe_contraction (BD-017)", "dialect_prelude_no_contraction (BD-013)"]
carrier = "BD-017, BD-013"
+++

# Floating-Point Contraction Detector in `f32` (`spark-contraction-detector`, KA-526)

- **Authority:** §21.23, Appendix M.20, `N21-KA` Note 6.
- **Gate:** `GATE-SPARK-01` (M0).
- **Classification:** `DESIGN arithmetic`.

## Derivation

Let $a = 1 + 2^{-12}$ and $c = 1 + 2^{-11}$, both exact in IEEE-754 binary32 (`f32`, 24 significand bits).

1. The exact product is
   $$a \cdot a = (1 + 2^{-12})^2 = 1 + 2^{-11} + 2^{-24}.$$
2. At exponent $0$, one unit in the last place (ulp) of `f32` is $2^{-23}$, so $2^{-24} = \tfrac{1}{2}\operatorname{ulp}(1)$ is an exact half-way tie between $1 + 2^{-11}$ (even LSB, $0$) and $1 + 2^{-11} + 2^{-23}$ (odd LSB, $1$).
3. Under IEEE-754 round-to-nearest-even without contraction:
   $$\operatorname{fl}(a \cdot a) = 1 + 2^{-11} = c \implies \operatorname{fl}(\operatorname{fl}(a \cdot a) - c) = 0.$$
4. With fused multiply-add contraction (`fma(a, a, -c)`):
   $$\operatorname{fma}(a, a, -c) = \operatorname{fl}\bigl((1 + 2^{-11} + 2^{-24}) - (1 + 2^{-11})\bigr) = 2^{-24} \ne 0.$$

## Negative control

Plant `N21c-30:spark.fused-form`: substituting the fused form `fma(a, a, -c)` returns $2^{-24}$ instead of $0$ and must be caught at `GATE-SPARK-01`.

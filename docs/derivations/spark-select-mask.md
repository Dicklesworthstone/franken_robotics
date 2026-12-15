+++
[[row]]
id = "KA-533"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_f32_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "dialect_select_mask (BD-018)", "kir_select_lint_blend_mutant (N21a-10)"]
carrier = "BD-018, N21a-10"
+++

# Masked Selection with Infinity in Unselected Arm (`spark-select-mask`, KA-533)

- **Authority:** §21.6, §35.7, Appendix M.20, `N21-KA` Note 7.
- **Classification:** `DESIGN`.

## Derivation

Let `pred = true`, $a = 1.0$, and $b = +\infty$ (in the unselected arm).
- The dialect primitive `select(pred, a, b)` evaluates bitwise selection without multiplying the unselected arm, returning $a = 1.0$ unchanged across every tier and backend (`host`, `referee`, `strict`, `lockstep`, `cuda`, `metal`).
- An arithmetic blend $m \cdot a + (1 - m) \cdot b$ with $m = 1.0$ computes $1.0 \cdot 1.0 + 0.0 \cdot (+\infty) = 1.0 + \text{NaN} = \text{NaN}$ under IEEE-754.

## Negative control

Plant `N21a-10:blend-mutant`: replacing `select(pred, a, b)` with the arithmetic blend returns `NaN` and must be caught (shared with `CX-219`).

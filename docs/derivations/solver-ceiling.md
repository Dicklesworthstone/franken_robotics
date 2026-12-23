+++
[[row]]
id = "KA-001"
tests = ["ka_part0_8::thesis_rows_recompute (N00-KA)", "ka_part0_8::corrected_values_pinned (N00-KA)", "ka_controls_part0_8::tolerances_set_for_001_003_004_006 (N00-33)", "solver_ceiling_precheck (N00-17)", "solver_ceiling_lock_refusal (BD-354)"]
carrier = "N00-17, BD-354"
+++

# Solver-Ceiling Pre-Check (`solver-ceiling`, KA-001)

- **Authority:** §0.7, Appendix M.1, `N00-KA`, reconciliation record `REC-01` (`N38b-50`).
- **Shared fixture note:** `KA-812` (`N36-KA`) shares this fixture with `same_as = "KA-001"` and appends its row and clauses here without creating a second file.

## Derivation (DESIGN arithmetic)

The recorded solver comparison has three warm medians:

| Quantity | Median |
|---|---|
| Composed batch, `T_comp` | 842.8 µs |
| Specialized batch, `T_spec` | 610.1 µs |
| Solver alone in the specialized batch, `T_solve` | 34.4 µs |

The specialized solver leaves a residual `T_res = 610.1 − 34.4 = 575.7 µs` that it does not touch (parsing,
assembly, checking, serialization, harness; not separately timed). The ratio of the batch medians is
`842.8 / 610.1 ≈ 1.381`; the reported `1.345×` warm and `1.088×` cold are medians of the per-fixture ratios.

Even an infinitely fast solver (`T_solve → 0`) leaves `T_res`. The exact upper bound on its speedup over the
composed batch is therefore:

```text
R_max = T_comp / T_res = 842.8 / 575.7 = 8428 / 5757 ≈ 1.463956922…
```

Rounded to two decimal places this prints `about 1.46×` (|1.46 − 8428/5757| ≈ 0.00396 ≤ 0.005).

## Reconciliation (`REC-01`, `N38b-50`)

An earlier prose attribution ("94% shared share", yielding `1.345 / 0.94 = 1.4308… ≈ 1.43×`)
had no support in the measurements and was withdrawn. The residual is
`575.7 / 610.1 = 94.4%` of the specialized batch, which is no share of the composed one and cannot be divided
into `1.345`.
The pinned rational value is `8428/5757` (`1.46`), never `1.43`.

## Obligation status

- **2026-12-19 (`N00-33`):** Tolerance settled as `printed-digits(2)` (`±0.005` around the exact rational `8428/5757` for the printed `"about 1.46"`, rule 2 of `N38b-27`, matching `REC-01` / `N38b-50`). Exact truth `8428/5757` is compared exactly; printed `1.46` lies within `0.005` while withdrawn `1.43` lies outside it.

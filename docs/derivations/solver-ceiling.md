+++
[[row]]
id = "KA-001"
tests = ["ka_part0_8::thesis_rows_recompute (N00-KA)", "ka_part0_8::corrected_values_pinned (N00-KA)", "solver_ceiling_precheck (N00-17)", "solver_ceiling_lock_refusal (BD-354)"]
carrier = "N00-17, BD-354"
owing = "N00-33"
+++

# Solver-Ceiling Pre-Check (`solver-ceiling`, KA-001)

- **Authority:** §0.7, Appendix M.1, `N00-KA`, reconciliation record `REC-01` (`N38b-50`).
- **Shared fixture note:** `KA-812` (`N36-KA`) shares this fixture with `same_as = "KA-001"` and appends its row and clauses here without creating a second file.

## Derivation (DESIGN arithmetic)

In the recorded solver comparison, the specialized batch runtime is `T_spec = 842.8 µs` and the
non-solver residual (parsing, assembly, checking, serialization, harness; not separately timed)
is `T_res = 575.7 µs` (with the composed solver taking `1.345×` specialized warm and `1.088×` cold).

Even an infinitely fast solver (`T_solver → 0`) cannot reduce total wall time below `T_res`.
The exact rational upper bound on observed batch speedup is therefore:

```text
R_max = T_spec / T_res = 842.8 / 575.7 = 8428 / 5757 ≈ 1.463956922…
```

Rounded to two decimal places this prints `about 1.46×` (|1.46 − 8428/5757| ≈ 0.00396 ≤ 0.005).

## Reconciliation (`REC-01`, `N38b-50`)

An earlier prose attribution ("94% shared share", yielding `1.345 / 0.94 = 1.4308… ≈ 1.43×`)
did not reconcile with the measured residual `575.7 µs` out of `842.8 µs` and was withdrawn.
The pinned rational value is `8428/5757` (`1.46`), never `1.43`.

## Obligation status

- Tolerance is `to-set`; `N00-33` closes the tolerance obligation at M0 before `GATE-GAUNT-02` may count `KA-001` as eligible.

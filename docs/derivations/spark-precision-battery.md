+++
[[row]]
id = "KA-541"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_owner_cells", "spark_precision_battery_anchored (BD-179)", "spark_precision_battery_energy_ledger (N21bp2-01)"]
carrier = "BD-179, N21bp2-01"
+++

# Precision Battery Over $10^6$ Steps to 1 km (`spark-precision-battery`, KA-541)

- **Authority:** §21.24, Appendix M.20, `N21-KA` Notes 4 and 5.
- **Gate:** `GATE-SPARK-05` (M2).
- **Classification:** `DESIGN`.

## Specification and tolerance rule

Over $10^6$ steps at world distances up to $1\text{ km}$ from the origin on `cuda` and `metal`, the battery checks three coupled invariants (tolerance bound via `GATE-SPARK-05`):
1. Lie-group membership error within $4\text{ ulp}$.
2. Closure and contact violations inside their declared envelopes.
3. Energy-ledger relative residual strictly under $10^{-4}$.

## Reconciliation Note 5 (dual-carrier ownership)

`KA-541` has two carriers with non-overlapping clauses:
- **`BD-179`** measures every clause of the precision battery except the energy-ledger residual (group-membership error within $4\text{ ulp}$, closure and contact violations inside envelopes, anchored positions, and periodic normalization) and closes on those clauses.
- **`N21bp2-01`** (which depends on `BD-179` and on the batched energy ledger `BD-208`) measures the energy-ledger residual clause ($< 10^{-4}$ relative) and records `GATE-SPARK-05` from the combined receipts of both carriers.

A row result for `KA-541` is a pass only when both carriers' clauses pass.

## Negative controls (owner-set, Note 4)

- **`(set: BD-179)`**: the uncentred $[0, 8)$ shift, absolute `f32` positions without anchoring, and normalization removed — each failing its corresponding measure.
- **`(set: N21bp2-01)`**: plain `f32` accumulators in `K-ledger-step`, pushing the relative energy-ledger residual past $10^{-4}$.

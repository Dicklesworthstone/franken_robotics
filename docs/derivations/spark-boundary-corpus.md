+++
pilot = "PILOT-PT-15"

[[row]]
id = "KA-529"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_f32_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_owner_cells", "spark_strict_predicate_2p24 (BD-030)", "kir_exact_predicate_typing (BD-053)", "spark_probe_boundary (N21b-40)"]
carrier = "BD-030, BD-053, N21b-40"

[[row]]
id = "KA-530"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_owner_cells", "frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "spark_boundary_corpus_2x65536 (BD-030)", "spark_probe_boundary (N21b-40)"]
carrier = "BD-030, N21b-40"
+++

# Spark Strict Predicate & $2 \times 65{,}536$ Boundary Corpus (`spark-boundary-corpus`, KA-529, KA-530)

- **Authority:** §21.8, §21.23, Appendix M.20, `N21-KA` Notes 3, 6, and 7.
- **Gate:** `GATE-SPARK-08` (M0).
- **Classification:** `FACT (PILOT-PT-15)` — remains `obligation: rerun` until `PILOT-PT-15` is `reproduced` by `BD-030` across `batch-cpu`, both RTX 4090 cards, and Metal.

## Derivation

### KA-529 — Strict predicate $2^{24} < 2^{24} + 1$

In IEEE-754 `f32`, $2^{24} = 16{,}777{,}216$ has $\operatorname{ulp}(2^{24}) = 2$, so $16{,}777{,}217$ is a tie halfway between $16{,}777{,}216$ (even) and $16{,}777{,}218$ (odd) and rounds to $16{,}777{,}216$:
$$\operatorname{fl}_{32}(16{,}777{,}217) = 16{,}777{,}216.$$
A bare `f32` comparison therefore evaluates $16{,}777{,}216 < 16{,}777{,}216 = \text{false}$, whereas both the exact integer kernel `K-x-pred` and the guarded kernel `K-g-pred` return `true` with identical bytes on `batch-cpu`, CUDA (RTX 4090), and Metal.

### KA-530 — Boundary corpus of $2 \times 65{,}536$ rows with exact ties

On the dense and wide $65{,}536$-row grids of `PILOT-PT-15` (`2^-28` lattice, comparing $4b < a + 2^{27}$):
- The exact integer kernel has $0$ errors and produces identical bytes on every backend.
- The guarded kernel defers whenever $|\hat{r}| \le 2^{-21}$, achieving $0$ errors after exact fallback and reporting the fallback fraction (recorded pilot counts: $0$ of $65{,}536$ dense rows decided on device; $58{,}254$ of $65{,}536$ wider-grid rows decided on device).
- The bare `f32` kernel mislabels rows (recorded pilot counts: $452$ false inclusions and $23{,}438$ false exclusions).

## Reconciliation Note 3 (plan-time pilot `PILOT-PT-15`)

KA-529 to KA-531 rest on the recorded plan-time pilot (a one-inequality boundary classifier on a $2^{-28}$ grid, run as a Metal command buffer on this Mac and as a CUDA kernel on each RTX 4090 of `trj`), registered as `PILOT-PT-15`. The pilot's counts ($452$, $23{,}438$, $58{,}254$) are `FACT` as recorded and must be reproduced at `GATE-SPARK-08` before any gate cites them.

## Negative controls

- KA-529: plant `N21c-30:spark.bare-f32-strict` (shared with `CX-216`).
- KA-530: plant `N21c-30:spark.bare-f32-corpus` (shared with `CX-216`).

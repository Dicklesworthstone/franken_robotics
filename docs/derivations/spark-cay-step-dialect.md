+++
[[row]]
id = "KA-525"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_is_complete", "frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "spark_cay_step_cross_backend (BD-020)", "spark_check_cay_step (BD-176)", "kernel_toolchain_cay_step_cpu (N21a-25)"]
carrier = "BD-020, BD-176, N21a-25"
+++

# Spark Dialect `K-cay-step` Cross-Backend Agreement (`spark-cay-step-dialect`, KA-525)

- **Authority:** §21.23, §21.24, Appendix M.20, `N21-KA`.
- **Gates:** `GATE-SPARK-00` (M0), `GATE-SPARK-02` (M2).
- **Classification:** `DESIGN`.

## Specification and tolerance rule

One shared dialect source for `K-cay-step` (the Cayley group update) is compiled for `batch-cpu`, CUDA, and Metal. Each backend must match the permanent Rust `batch-cpu` reference inside its declared determinism class:

- **D1:** bit-equal across `batch-cpu`, CUDA, and Metal.
- **D3:** at most 4 ulp per kernel output relative to the Rust reference.

The tolerance is entered as `tolerance = { kind = "gate", id = "GATE-SPARK-02" }`, binding this determinism-class rule to `GATE-SPARK-00` and `GATE-SPARK-02`.

## Negative control

Plant `N21c-30:spark.contraction-prelude`: a dialect prelude with floating-point contraction switched on must produce a detectable divergence from the uncontracted reference and fail `GATE-SPARK-00` / `GATE-SPARK-02`.

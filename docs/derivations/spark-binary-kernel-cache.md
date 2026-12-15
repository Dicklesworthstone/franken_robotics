+++
[[row]]
id = "KA-536"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "spark_kernel_cache_key_and_warm_load (BD-173)", "spark_binary_cache_digest (N21b-12)"]
carrier = "BD-173, N21b-12"
+++

# Binary Kernel Cache Identity and Warm Load (`spark-binary-kernel-cache`, KA-536)

- **Authority:** §21.10, §21.23, Appendix M.20, `N21-KA` Note 7.
- **Gate:** `GATE-SPARK-11` (M2).
- **Classification:** `DESIGN`.

## Specification

1. Cache keys commit to the cryptographic digest of kernel source, compiler options, compiler identity, and driver identity. A one-byte change in any of those inputs is strictly a cache miss.
2. A warm start with an unmodified key loads every kernel from cache with zero compiler invocations.

## Negative control

Plant `N21c-31:spark.cache-corrupt`: a single-byte corruption in a cached binary entry must be rejected by digest verification before load.

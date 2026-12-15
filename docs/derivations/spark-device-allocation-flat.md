+++
[[row]]
id = "KA-543"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_fields_present", "spark_arena_flat_allocation (BD-173)", "spark_hot_path_zero_alloc (N21b-10)"]
carrier = "BD-173, N21b-10"
+++

# Flat Device Allocation After Environment Creation (`spark-device-allocation-flat`, KA-543)

- **Authority:** §21.10, §21.22, Appendix M.20, `N21-KA` Note 2.
- **Gate:** `GATE-SPARK-11` (M2).
- **Classification:** `DESIGN`.

## Specification

After environment creation completes, allocated device bytes remain strictly flat (`delta == 0`) over $10^6$ simulation steps on `cuda` and `metal` (`INV-SPARK-03`).

## Negative control

Added by this registry (Note 2, `DESIGN`): one planted device allocation inside a hot-path kernel launch must move the allocation counter and fail `GATE-SPARK-11`.

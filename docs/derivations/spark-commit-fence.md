+++
[[row]]
id = "KA-537"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "spark_commit_fence_faults (N21b-07)", "spark_device_fault_retry (BD-175)", "spark_cuda_launch_faults (BD-172)"]
carrier = "N21b-07, BD-175, BD-172"
+++

# Commit Fence Under Injected Command-Buffer Faults (`spark-commit-fence`, KA-537)

- **Authority:** §21.9, §21.23, Appendix M.20, `N21-KA` Note 7.
- **Gate:** `GATE-SPARK-12` (M2).
- **Classification:** `DESIGN`.

## Specification

Under rule R2 (two committed slabs + `K-commit` fence) subjected to $10^3$ injected command-buffer faults on Metal (and launch faults on CUDA via `BD-172`):
1. Final digests are bit-identical to the unfaulted run.
2. Each faulted attempt retries at most four times with growing waits, then refuses with `FROB-REF-607`.
3. Every retry is counted in the emitted receipt.

## Negative control

Plant `N21c-31:spark.fence-disabled`: disabling the commit fence must expose digest mismatch under injected faults and fail `GATE-SPARK-12`.

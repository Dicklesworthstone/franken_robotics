+++
[[row]]
id = "KA-542"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_fields_present", "spark_device_fault_cancellation (BD-175)", "spark_cancel_drain_protocol (N21b-22)", "spark_watchdog_fault_refusals (N21b-23)"]
carrier = "BD-175, N21b-22, N21b-23"
+++

# Device Cancellation and Fault Injection (`spark-device-cancellation`, KA-542)

- **Authority:** §21.24, Appendix M.20, `N21-KA` Note 2.
- **Gate:** `GATE-SPARK-06` (M2).
- **Classification:** `DESIGN`.

## Specification

1. Every injected device fault produces its exact typed refusal.
2. Allocated device memory returns to baseline with zero leaked bytes after $10^3$ cancellation cycles.
3. Every drain report is executor-minted (unforgeable by callers).

## Negative control

Added by this registry (Note 2, `DESIGN`): a dropped handle presented in place of an executor-minted drain report must be rejected.

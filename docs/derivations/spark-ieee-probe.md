+++
[[row]]
id = "KA-540"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_fields_present", "spark_ieee_probe_exhaustive_f32 (BD-017)"]
carrier = "BD-017"
+++

# Device Family IEEE-754 Probe (`spark-ieee-probe`, KA-540)

- **Authority:** §21.24, Appendix M.20, `N21-KA` Note 2.
- **Gate:** `GATE-SPARK-01` (M0).
- **Classification:** `DESIGN`.

## Specification

Per device family (`cuda`, `metal`):
1. `f32` square root (`sqrt`) and reciprocal (`1/x`) agree bit for bit with the correctly rounded IEEE-754 reference across all $2^{32}$ bit patterns.
2. Binary operations `+`, `-`, `*`, `/` are verified across $10^9$ sampled operand pairs including subnormal and overflow edges.
3. Subnormal and NaN propagation behaviour are recorded, determining the device family's highest attainable determinism class.

## Negative control

Added by this registry (Note 2, `DESIGN`): compiling a probe kernel with floating-point contraction enabled must alter the recorded determinism class.

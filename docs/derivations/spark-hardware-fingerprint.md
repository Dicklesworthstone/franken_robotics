+++
pilot = "PILOT-PT-S2"

[[row]]
id = "KA-546"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_owner_cells", "spark_fingerprint_both_machines (BD-029)", "spark_fingerprint_schema (N21c-01)", "metal_working_set_rerun (N00-35)"]
carrier = "BD-029, N21c-01, N00-35"
+++

# Hardware Fingerprint of Both Fleet Machines (`spark-hardware-fingerprint`, KA-546)

- **Authority:** §21.16, §21.24, Appendix M.20, `N21-KA` Note 2.
- **Gate:** `GATE-SPARK-07` (M0).
- **Classification:** `FACT (PILOT-PT-S2)` — remains `obligation: rerun` until `PILOT-PT-S2` (Metal working-set limit and largest single buffer, re-run by `N00-35`) is `reproduced`.

## Specification and tolerance rule

The hardware fingerprint record `frob.fingerprint/1` reproduces the starting fleet values:
- macOS M5 Ultra host: 36 CPU cores, 80-core GPU, 256 GB unified memory, Metal working-set limit $\approx 222.7\text{ GiB}$, largest single Metal buffer $\approx 167.0\text{ GiB}$.
- Linux `trj` host: two RTX 4090 GPUs of 24 GB each with no peer link.
- Every schema field is either measured or explicitly tagged `unavailable` with a reason.
- Tolerance (`tolerance = { kind = "gate", id = "GATE-SPARK-07" }`): two runs agree identically on every discrete field and within 5% on every measured rate.

## Negative control

Added by this registry (Note 2, `DESIGN`): a fingerprint record with one field silently absent must fail completeness at `GATE-SPARK-07`.

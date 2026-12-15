+++
[[row]]
id = "KA-534"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "spark_place_strict_refusal (BD-178)", "spark_placement_shim_counters (N21b-28)", "spark_planner_refusal_604 (N21b-29)"]
carrier = "BD-178, N21b-28, N21b-29"
+++

# Strict Placement Planner Refusal & Transfer Counters (`spark-strict-placement`, KA-534)

- **Authority:** §21.12, §21.23, Appendix M.20, `N21-KA` Note 7.
- **Gate:** `GATE-SPARK-09` (M2).
- **Classification:** `DESIGN`.

## Specification and tolerance rule

With one device kernel withheld for every pipeline stage under strict placement:
1. The placement planner must refuse with `FROB-REF-604` before any world is stepped (zero episodes executed).
2. Receipt counters for host-device transfers and synchronizations must match an instrumented shim (exact for the refusal; within one count for counters — entered as `tolerance = { kind = "gate", id = "GATE-SPARK-09" }`).

## Negative control

Plant `N21c-31:spark.mixed-allowed-counterpart`: submitting the same request under `mixed-allowed` must record `actual != requested` in `frob.placement/1` and fail a strict-placement claim.

+++
[[row]]
id = "KA-545"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_owner_cells", "spark_variant_slot_admission (BD-183)", "spark_topology_variant_tables (N21b-16)"]
carrier = "BD-183, N21b-16"
+++

# Model-Variant Admission Into a Free Slot (`spark-variant-slot-admission`, KA-545)

- **Authority:** §21.11, §21.24, Appendix M.20, `N21-KA` Note 4.
- **Gate:** `GATE-SPARK-10` (M2).
- **Classification:** `DESIGN`.

## Specification

Admitting a new model variant into a free slot among 256 topology variants sharing one size bucket:
1. Leaves every other live world's digest bit-identical.
2. Reuses one captured graph with zero shader/kernel recompilations after warm-up.

## Negative control (owner-set, Note 4)

`(set: N21b-16)`: a planted admission that overwrites rows of a slot still referenced by a live world changes that world's digest and must be caught at `GATE-SPARK-10`.

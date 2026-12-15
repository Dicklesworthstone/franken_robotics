+++
[[row]]
id = "KA-538"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "spark_specialized_bit_identity (BD-371)"]
carrier = "BD-371"
+++

# Specialized vs Generic Kernel Bit-Identity (`spark-specialized-bit-identity`, KA-538)

- **Authority:** §21.18, §21.23, Appendix M.20, `N21-KA` Note 7.
- **Gate:** `GATE-SPARK-14` (M4).
- **Classification:** `DESIGN`.

## Specification

Across $10^6$ states on CUDA and Metal, every specialized kernel (folded constants, unrolled loops) must produce bit-identical outputs to its generic data-driven counterpart (`INV-SPARK-09`).

## Negative control

Plant `N21c-31:spark.specialized-reassociated`: a reassociated variant of a specialized kernel that shifts even 1 ulp on any state must be refused with `FROB-REF-613` at `GATE-SPARK-14`.

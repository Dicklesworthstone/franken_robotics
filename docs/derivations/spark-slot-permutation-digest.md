+++
[[row]]
id = "KA-535"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "spark_device_digest_slot_free (N21a-23)", "spark_check_slot_permutation (N21b-33)", "spark_batch_composition_invariance (BD-181)"]
carrier = "N21a-23, N21b-33, BD-181"
+++

# Slot-Permutation Invariance of the Run Digest (`spark-slot-permutation-digest`, KA-535)

- **Authority:** §21.8, §21.23, Appendix M.20, `N21-KA` Notes 7 and 9.
- **Gate:** `GATE-SPARK-15` (M2).
- **Classification:** `DESIGN`.

## Derivation

The run digest is defined as the wrapping sum of per-world digests keyed by world address (commutative and associative over $\mathbb{Z}/2^{32}\mathbb{Z}$ per word, independent of physical slot index). Permuting worlds across slots leaves every per-world digest and their wrapping sum bit-identical on every site (`host`, `referee`, `strict`, `lockstep`, `cuda`, `metal`).

## Reconciliation Note 9 (owner gate `GATE-SPARK-15`)

The plan prints no gate for the run digest under slot permutation. This registry assigns `owner = "GATE-SPARK-15"` (DESIGN), the M2 batch-composition invariance gate whose arrangements include slot permutation and which enforces `INV-NUM-01` (results placed by index or address, never by arrival). Carrier `N21b-33` runs the slot sweep kernel by kernel, and the gate's bead `BD-181` depends on it. Assigning `GATE-SPARK-15` ensures the seeded negative control attaches to an active gate instead of floating unattached.

## Negative control

Plant `N21c-31:spark.digest-slot-chain`: a digest that chains per-world digests sequentially in slot order changes under slot permutation and must be caught at `GATE-SPARK-15`.

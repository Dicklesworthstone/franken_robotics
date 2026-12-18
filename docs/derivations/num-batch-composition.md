+++
[[row]]
id = "KA-785"
tests = ["frob-conformance::batch_composition::ka_785_world_trajectory_independent_of_cotenancy (BD-181)", "frob-kernels::batch_invariance::ka_785_slot_bucket_shard_invariance (N35-15)"]
carrier = "BD-181, N35-15, N35-17"
pending = "BD-181"
+++

# Batch-Composition Invariance (`num-batch-composition`, KA-785)

- **Authority:** §35.5, §35.14, Appendix M.34, `N35-KA`.
- **Owner:** `GATE-SPARK-15` (M2); carries `INV-NUM-03`.
- **Classification:** `DESIGN`.

## Derivation

Under `INV-NUM-03`, given a fixed policy (weights and frozen normalizers), a world's trajectory is a pure function of its `WorldAddr` (`run_seed`, `namespace`, `world`, `episode`, `fork`), design, scene, and task. Running one world isolated, across 100 random co-tenancies, under arbitrary slot permutation, at two distinct bucket capacities, and across 1 vs 2 shards must produce bit-identical 4-word integer per-world state-slab digests across 1,000 episodes of both reference workloads `Q` (12 joints, 18 DOF, 32 contacts, 160 rows, 2 ms) and `H` (29 joints, 35 DOF, 64 contacts, 320 rows, 2 ms) on `batch-cpu` and each device family.

## Negative control

A kernel containing a batch-wide floating-point reduction that feeds back into per-world state couples a world's rounding trajectory to its co-tenants, changing the per-world digest and failing `GATE-SPARK-15`.

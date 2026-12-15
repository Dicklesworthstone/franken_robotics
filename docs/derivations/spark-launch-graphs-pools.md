+++
[[row]]
id = "KA-544"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_fields_present", "spark_cuda_launch_graphs_and_pools (BD-172)", "spark_stepplan_snapshot_epochs (N21b-02)"]
carrier = "BD-172, N21b-02"
+++

# Launch Graphs, Pools, and Epoch Snapshot Reads (`spark-launch-graphs-pools`, KA-544)

- **Authority:** §21.24, Appendix M.20, `N21-KA` Note 2.
- **Gate:** `GATE-SPARK-12` (M2).
- **Classification:** `DESIGN`.

## Specification

Across `cuda` and `metal`:
1. Zero graph captures occur after warm-up completes.
2. Zero host-device synchronizations occur inside a simulation chunk.
3. Zero pool memory bytes leak after $10^3$ cancellation cycles.
4. $10^5$ snapshot reads each match the digest emitted for their committed epoch.

## Negative control

Added by this registry (Note 2, `DESIGN`): a shape change planted mid-rollout must raise the graph-capture counter and be refused at `GATE-SPARK-12`.

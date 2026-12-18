+++
[[row]]
id = "KA-793"
tests = ["frob-core::streams::ka_793_entity_keyed_disturbance_push_invariant (N35-24)", "frob-kernels::philox::ka_793_addressed_disturbance_stream (BD-180)"]
carrier = "N35-24, BD-180, BD-200"
pending = "N35-24"
+++

# Entity-Keyed Addressed Disturbance Streams (`num-addressed-streams`, KA-793)

- **Authority:** §35.9, §35.14, Appendix M.34, `N35-KA`.
- **Owner:** `GATE-SPARK-15` (M2).
- **Classification:** `DESIGN` (host form developer-level at M1 via `N35-24`).

## Derivation

Under counter-based addressed streams (`N35-23`, `N35-24`), a disturbance push is drawn strictly from `(WorldAddr, physical_time_tick, stream = "disturbance-process", entity = hash(disturbance_name))`. Adding an extra leg (and its per-leg draws) to design B never shifts the counter of the `disturbance-process` stream, so design A and design B receive the exact same push.

## Negative control

A stateful sequential stream `r0, r1, r2, ...` gives design A draw `r0` for the push, while design B consumes `r0` for its extra leg and receives `r1` for the push, breaking paired comparison.

+++
[[row]]
id = "KA-795"
tests = ["frob-conformance::streams::ka_795_draw_table_invariance (N35-16)", "frob-kernels::philox::ka_795_counter_draws_slot_independent (BD-180)"]
carrier = "N35-16, N35-22, N35-23, BD-180"
pending = "N35-16"
+++

# Draw-Table Invariance Across Placement and Streams (`num-draw-invariance`, KA-795)

- **Authority:** §35.9, §35.13, Appendix M.34, `N35-KA`.
- **Owner:** `GATE-SPARK-15` (M2); carries `INV-NUM-04`.
- **Classification:** `DESIGN`.

## Derivation

Under `INV-NUM-04`, every pseudo-random draw is computed purely from `(WorldAddr, step, stream_id)` using the counter-based Philox generator (`N35-22`, `N35-23`, `BD-180`). Physical slot, bucket capacity, shard placement, and backend choice never enter the key, and appending a new stream to `registries/streams.toml` never alters any existing stream's identifier or draws.

## Negative control

None stated at plan time; remains `obligation: control` until `N35-16` registers its two controls: keying draws by physical slot index, and renumbering an existing stream registry entry.

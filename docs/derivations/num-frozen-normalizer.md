+++
[[row]]
id = "KA-787"
tests = ["frob-learn::normalizer::ka_787_frozen_normalizer_matches_isolated_actions (N35-14)", "frob-conformance::batch_composition::ka_787_normalizer_invariance (BD-181)"]
carrier = "N35-14, N35-15, BD-181, N35-17"
pending = "N35-14"
+++

# Frozen Observation Normalizer Within Collection Segments (`num-frozen-normalizer`, KA-787)

- **Authority:** §35.5, §35.14, Appendix M.34, `N35-KA`.
- **Owner:** `GATE-SPARK-15` (M2).
- **Classification:** `DESIGN`.

## Derivation

Consider two co-resident worlds observing scalar values `1` and `3`. When observation normalizers are frozen for the duration of a collection segment (and treated as constants of the policy during evaluation), each world transforms its observation with the identical frozen statistics whether run alone or together, so its action sequence equals that of its isolated run bit-for-bit.

## Negative control

Updating a running batch mean inside the collection segment yields batch mean `(1 + 3) / 2 = 2`, producing centred values `1 - 2 = -1` and `3 - 2 = +1`, whereas the first world alone computes mean `1` and sees `1 - 1 = 0`.

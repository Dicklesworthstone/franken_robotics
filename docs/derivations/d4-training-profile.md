+++
rows = ["KA-834", "KA-959"]
carrier = "N37-28, N37-29"
+++

# d4-training-profile (KA-834, KA-959)

- **KA-834** (`GATE-SAFE-09`, `M3`): A result produced under the nondeterministic training profile (D4) -> Refused on each of the five paths (paired statistics, promotion, qualification, certificate, build packet); same policy re-evaluated under D2 is accepted. Negative control: The D4 result offered unlabeled (N37-28, N37-29).
- **KA-959** (`GATE-SAFE-09`, `M3`): D4-trained policy evaluated twice under deterministic device profile (device-replay) -> Identical digests; evaluation is D2. Negative control: Build propagating weights training class into evaluation is refused (N37-28).

+++
[[row]]
id = "KA-945"
carrier = "BD-388, N30a-44"
pending = "N30a-44"
tests = ["ground_ka_registry::ground_ka_rows_are_sixteen (N30-KA; binding bead: N30a-44)"]
+++

# ground-scope-change-retirement (KA-945)

- **Section:** `§30.13` | **Owner gate:** `GATE-GROUND-07` | **Due:** `M5`
- **Tier / sites:** `G1` · `referee`
- **Carriers:** `BD-388, N30a-44`

## Derivation

Added per Round-4 review note #1 (slice F-U30a) so `GATE-GROUND-07`'s third clause ('every scope change fires') has a receipt-bearing known-answer row (`N38b-19`). Nine planted scope changes on calibrated synthetic cells (controller, firmware, part replaced, part re-lubricated, surface, envelope, instrument calibration, new card version, kernel digest; `origin = "synthetic"`) each retire calibration with their typed reason (9 of 9). Negative control: a scope check ignoring firmware reads 8 of 9 (`N30a-44:ground-scope-ignore-firmware`).

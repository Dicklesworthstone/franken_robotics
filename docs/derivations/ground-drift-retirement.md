+++
[[row]]
id = "KA-730"
carrier = "N30a-41, N30a-42, N30a-44"
pending = "N30a-44"
tests = ["ground_ka_registry::ground_ka_rows_are_sixteen (N30-KA; binding bead: N30a-44)"]
+++

# ground-drift-retirement (KA-730)

- **Section:** `§30.13, §30.21` | **Owner gate:** `GATE-GROUND-07` | **Due:** `M5`
- **Tier / sites:** `G0` · `referee`
- **Carriers:** `N30a-41, N30a-42, N30a-44`

## Derivation

Under a planted +30% friction step after episode $k$ on synthetic rehearsal logs (`origin = "synthetic"`), the rank and miss e-processes retire calibration within 20 episodes in $\ge 90\%$ of resamples while null runs retain false retirement $\le 5\%$ over $10^4$ runs (`GATE-GROUND-07`).

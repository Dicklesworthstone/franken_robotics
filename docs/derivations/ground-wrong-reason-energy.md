+++
[[row]]
id = "KA-727"
carrier = "N30a-24, N30a-26"
pending = "N30a-26"
tests = ["ground_ka_registry::ground_ka_rows_are_sixteen (N30-KA; binding bead: N30a-26)"]
+++

# ground-wrong-reason-energy (KA-727)

- **Section:** `§30.9, §30.21` | **Owner gate:** `GATE-GROUND-04` | **Due:** `M5`
- **Tier / sites:** `G1` · `referee`
- **Carriers:** `N30a-24, N30a-26`

## Derivation

A compensating error scaling both torque constant $k_t$ and friction matches kinematic speed on a synthetic rig (`origin = "synthetic"`) while violating electrical-to-mechanical power balance. The energy cross-check labels the fit `wrong-reason` (`GATE-GROUND-04`). DESIGN negative control: disabling the energy check admits the wrong-reason fit.

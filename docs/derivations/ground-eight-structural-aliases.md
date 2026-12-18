+++
[[row]]
id = "KA-722"
carrier = "N30a-15, BD-390, N30a-19"
pending = "N30a-19"
tests = ["ground_ka_registry::ground_ka_rows_are_sixteen (N30-KA; binding bead: N30a-19)"]
+++

# ground-eight-structural-aliases (KA-722)

- **Section:** `§30.8, §30.21` | **Owner gate:** `GATE-GROUND-03` | **Due:** `M5`
- **Tier / sites:** `G1` · `host`
- **Carriers:** `N30a-15, BD-390, N30a-19`

## Derivation

Each of the eight structural aliases yields a rank-deficient Fisher information matrix whose null-space vector identifies the exact confounded parameter combination (8 of 8 flagged, exact verdict under `GATE-GROUND-03`). Negative control: disabling the `FROB-REF-879` alias fit guard permits an aliased fit to be issued.

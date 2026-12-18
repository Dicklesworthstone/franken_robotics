+++
[[row]]
id = "KA-391"
carrier = "BD-161, BD-168"
pending = "BD-161"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-161, BD-168)"]
+++

# Ten-High Box Stack Stability (KA-391)

- **Section:** `§18.16` | **Owner gate:** `GATE-TRAC-01` | **Due:** `M1`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `BD-161, BD-168`

## Derivation

A ten-high stack of identical boxes in static contact must remain at rest over 10 s with total centre-of-mass drift below $1\,\mathrm{mm}$ (`abs 1e-3` m).
Owner-set negative control (N18b-32): position-level Baumgarte/penetration correction that injects kinetic energy causes visible jitter/drift.

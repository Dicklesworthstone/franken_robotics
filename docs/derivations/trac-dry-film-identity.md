+++
[[row]]
id = "KA-406"
carrier = "BD-230"
pending = "BD-230"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-230)"]
+++

# Dry-Card Bit Identity at Zero Film (KA-406)

- **Section:** `§18.8, §18.16 (INV-TRAC-07)` | **Owner gate:** `GATE-TRAC-05` | **Due:** `M3`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Carriers:** `BD-230`

## Derivation

When initial film thickness $h_0 = 0$, the film law must bypass hydrodynamic blending and reproduce the dry friction card $\mu_d$ bit for bit across all tiers (`INV-TRAC-07`, `exact`).
Owner-set negative control (N18b-32): evaluating a smooth blend at $h_0 = 0$ introduces ULP rounding drift.

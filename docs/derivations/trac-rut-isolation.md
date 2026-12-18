+++
[[row]]
id = "KA-419"
carrier = "N18b-17, BD-366"
pending = "N18b-17"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18b-17, BD-366)"]
+++

# Deformable Terrain Rut Isolation Across Resets (KA-419)

- **Section:** `§18.10, §18.16` | **Owner gate:** `GATE-TRAC-08` | **Due:** `M4`
- **Tier / sites:** `G4` · `lockstep`
- **Carriers:** `N18b-17, BD-366`

## Derivation

Each episode maintains isolated terrain rut state; across $10^3$ episode resets, residual height-field leakage from prior ruts is identically zero (`exact`, `GATE-TRAC-08`).
Owner-set negative control (N18b-32): a shared un-cleared rut buffer leaks previous deformations into subsequent episodes.

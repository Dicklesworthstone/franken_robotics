+++
[[row]]
id = "KA-396"
carrier = "BD-085"
pending = "BD-085"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-085)"]
+++

# Painlevé Rod Indeterminacy (KA-396)

- **Section:** `§16.5, §18.16` | **Owner gate:** `GATE-TRAC-01` | **Due:** `M1`
- **Tier / sites:** `G1` · `referee`
- **Carriers:** `BD-085`

## Derivation

In the classical Painlevé rod configuration where rigid Coulomb contact admits multiple acceleration solutions (or no bounded normal force), the referee must return `FROB-REF-224` and emit no trajectory number (`exact` verdict).
Negative control: a solver that silently selects one branch among distinct motions.

+++
[[row]]
id = "KA-405"
carrier = "BD-230"
pending = "BD-230"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-230)"]
+++

# Couette Shear on a Full Film (KA-405)

- **Section:** `§18.8, §18.16` | **Owner gate:** `GATE-TRAC-05` | **Due:** `M3`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `BD-230`

## Derivation

For film thickness $h \ge 3\sigma$, asperity contact vanishes and tangential shear equals exact Newtonian Couette drag $F = \eta v A / h$ (`1e-6` relative in `f64`, `GATE-TRAC-05`).
Owner-set negative control (N18b-32): dropping the viscous film shear term.

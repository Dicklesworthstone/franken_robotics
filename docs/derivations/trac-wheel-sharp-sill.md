+++
[[row]]
id = "KA-409"
carrier = "BD-086, BD-161"
pending = "BD-086"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-086, BD-161)"]
+++

# Torque-Driven Wheel Over a Sharp Sill (KA-409)

- **Section:** `§18.4, §18.16 (INV-TRAC-06)` | **Owner gate:** `GATE-TRAC-06` | **Due:** `M1`
- **Tier / sites:** `G1` · `referee, strict`
- **Carriers:** `BD-086, BD-161`

## Derivation

A torque-driven wheel climbing a sharp sill transitions cleanly through contact features `(flat, edge, top)` with work and impulse converging within 1% of refined values at $h/4$ and zero unexplained couple above $10^{-9}\,\mathrm{N\cdot m}$ in `f64` (`INV-TRAC-06`, `GATE-TRAC-06`).
Negative control: retaining stale tangential contact memory across a feature transition.

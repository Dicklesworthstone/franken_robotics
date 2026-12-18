+++
[[row]]
id = "KA-392"
carrier = "BD-080, BD-085"
pending = "BD-080"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-080, BD-085)"]
+++

# Dropped Body Inelastic Passivity (KA-392)

- **Section:** `§18.16` | **Owner gate:** `GATE-TRAC-01` | **Due:** `M1`
- **Tier / sites:** `G1` · `referee, strict, lockstep`
- **Carriers:** `BD-080, BD-085`

## Derivation

Under an inelastic impact law ($e \in [0, 1]$, here $e = 0$), total mechanical energy $E = T + V$ satisfies $\Delta E \le 0$ at every step (`exact` sign).
Owner-set negative control (N18b-32): restitution $e > 1$ increases mechanical energy on bounce.

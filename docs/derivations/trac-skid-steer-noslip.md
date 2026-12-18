+++
[[row]]
id = "KA-418"
carrier = "BD-245, BD-365"
pending = "BD-245"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-245, BD-365)"]
+++

# Skid-Steer Overconstrained Lateral No-Slip (KA-418)

- **Section:** `§18.9, §18.16` | **Owner gate:** `GATE-TRAC-08` | **Due:** `M4`
- **Tier / sites:** `G1` · `host`
- **Carriers:** `BD-245, BD-365`

## Derivation

Imposing exact lateral non-holonomic no-slip at longitudinal stations $+a$ and $-a$ ($a > 0$) gives $v_y + a\omega = 0$ and $v_y - a\omega = 0$; subtracting yields $2a\omega = 0 \implies \omega = 0$ (and $v_y = 0$, `exact`).
Negative control: treating a tracked skid-steer base as a rolling no-slip constraint that still turns.

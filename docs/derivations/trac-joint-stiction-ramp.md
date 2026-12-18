+++
[[row]]
id = "KA-402"
carrier = "N18a-32, BD-084, BD-155"
pending = "N18a-32"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18a-32, BD-084, BD-155)"]
+++

# Joint Stiction Breakaway Under Torque Ramp (KA-402)

- **Section:** `§18.7, §18.16` | **Owner gate:** `GATE-TRAC-04` | **Due:** `M2`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `N18a-32, BD-084, BD-155`

## Derivation

A joint with dry static friction threshold $\tau_s$ driven by a linear torque ramp $\tau(t) = k t$ remains stuck for $t < \tau_s/k$ and breaks away at $t = \tau_s/k$ (1% tolerance, `GATE-TRAC-04`).
Owner-set negative control (N18b-32): viscous-only friction allows immediate motion at $t = 0^+$.

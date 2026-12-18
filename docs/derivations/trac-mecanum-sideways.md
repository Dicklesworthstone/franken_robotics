+++
[[row]]
id = "KA-394"
carrier = "N18b-02, BD-167, BD-161"
pending = "N18b-02"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18b-02, BD-167, BD-161)"]
+++

# Mecanum Base Lateral Command (KA-394)

- **Section:** `§18.16` | **Owner gate:** `GATE-TRAC-01` | **Due:** `M1`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `N18b-02, BD-167, BD-161`

## Derivation

A four-wheel X-pattern mecanum base with alternating $\pm 45^\circ$ passive roller axes commanded purely sideways translates laterally with yaw error below $1^\circ$ (`abs 1` deg).
Owner-set negative control (N18b-32): setting all roller axes parallel eliminates the lateral force cancellation and induces large yaw/longitudinal error.

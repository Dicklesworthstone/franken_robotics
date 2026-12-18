+++
[[row]]
id = "KA-393"
carrier = "BD-166, BD-161"
pending = "BD-166"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-166, BD-161)"]
+++

# Capsule Against Spherical Distance Field (KA-393)

- **Section:** `§18.16` | **Owner gate:** `GATE-TRAC-01` | **Due:** `M1`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `BD-166, BD-161`

## Derivation

Signed-distance queries of a capsule against a spherical SDF brick satisfy $|\hat{g} - g_{\text{exact}}| \le \epsilon_{\text{interp}}$, the brick's stated interpolation bound (`GATE-TRAC-01`).
Owner-set negative control (N18b-32): halving the brick's published bound causes true samples to exceed the claimed error envelope.

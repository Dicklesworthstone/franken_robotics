+++
[[row]]
id = "KA-401"
carrier = "BD-154"
pending = "BD-154"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-154)"]
+++

# Isotropic Tangent-Plane Diagonal Friction (KA-401)

- **Section:** `§18.16` | **Owner gate:** `GATE-TRAC-04` | **Due:** `M2`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `BD-154`

## Derivation

Under the circular/ellipsoidal Coulomb cone $\|\lambda_t\|_2 \le \mu N$, maximum traction along the $45^\circ$ diagonal of the tangent basis equals $\mu N$ (`GATE-TRAC-04`, 0.5% tolerance).
Negative control: a pyramid cone $|\lambda_{t1}| \le \mu N, |\lambda_{t2}| \le \mu N$ permits $\sqrt{2}\mu N = 1.4142\mu N$ along the diagonal.

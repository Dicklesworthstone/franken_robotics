+++
[[row]]
id = "KA-414"
carrier = "N18a-28"
pending = "N18a-28"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18a-28)"]
+++

# Load-Weighted Slip Quadrature Invariance (KA-414)

- **Section:** `§18.16` | **Owner gate:** `GATE-TRAC-01` | **Due:** `M1`
- **Tier / sites:** `G3` · `host, referee, strict, lockstep, cuda, metal`
- **Carriers:** `N18a-28`

## Derivation

The load-weighted slip metric $\frac{\sum_i w_i \|v_{t,i}\|}{\sum_i w_i}$ is invariant under duplicating any quadrature point while halving its load weight $w_i \mapsto (w_i/2, w_i/2)$.
Tolerance (set: N18b-32, DESIGN): $10^{-12}$ relative in `f64` (`rel 1e-12`).
Owner-set negative control (N18b-32): unweighted sum of point speeds changes under point duplication.

+++
rows = ["KA-599"]
carrier = "N24a-20"
pending = "N24a-20"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24a-20, N24b-11, N24b-22, BD-202)"]
+++
# Slip Metric Quadrature Refinement Invariance (KA-599)

- **Section:** `§24.8`, `§24.16` | **Owner gate:** `GATE-ARENA-06` | **Due:** `M2`
- **Tier / site:** `G3 · referee` | **Tolerance:** `rel 1e-12` in double precision
- **Carriers:** `N24a-20`, `N24b-11`, `N24b-22`, `BD-202`

## Analytic Derivation

- Load-weighted slip speed is `S = (sum_i N_i * ||v_t,i||) / (sum_i N_i)`.
- Replacing contact quadrature point `k` of normal load `N_k` with two colocated points each carrying `N_k / 2` leaves both numerator and denominator strictly unchanged (`(N_k/2)*v + (N_k/2)*v = N_k*v`).
- **Negative control:** an unweighted sum of point speeds increases by `||v_t,k||` under duplication.

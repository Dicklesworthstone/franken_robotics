+++
rows = ["KA-565"]
tests = ["frob-conformance::cx_reflex::cx_236_point_jacobian_vs_space_rows"]
pending = "N22b-03"
carrier = "N22b-02, N22b-03, N22b-05, BD-336"
+++

# Reflex Known Answer `KA-565` (`reflex-ka-565-two-link-witness`)

- **Section:** §22.10, §22.16
- **Owner gate:** GATE-REFLEX-08
- **Tier / sites:** `G1` · host
- **Due:** `M4`
- **Carrying beads:** N22b-02, N22b-03, N22b-05, BD-336

## Case and Truth

- **Case:** Two-link arm links 0.4 m and 0.3 m at angles (0, pi/2), tool (0.4, 0.3) m, J = [[-0.3, -0.3], [0.4, 0.0]], torque limit 2.5 N*m, required force (10, 0) N
- **Truth:** 25/3
- **Negative control:** Lower rows of a space-frame screw Jacobian give a wrong force bound instead of 25/3 N along c = (1, 0) (N22b-02, N22b-03, N22b-05, BD-336)

## Derivation

Exact rational kinematics: $J = [[-3/10, -3/10], [4/10, 0]]$, $\tau = J^\top F = (-3 F_x/10 + 4 F_y/10, -3 F_x/10)$. For $F = (10, 0)\,\text{N}$, $\tau = (-3, -3)\,\text{N}\cdot\text{m}$. Joint-2 limit $|\tau_2| \le 5/2$ forces $|F_x| \le (5/2)/(3/10) = 25/3\,\text{N} < 10\,\text{N}$ along witness $c = (1, 0)$.

+++
[[row]]
id = "KA-498"
carrier = "BD-190, N20b-13"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-conformance::docking_exact_boundary"]
+++

# KA-498: Docking boundary, packet on time: three one-second ticks, x0 = v0 = 0, acceleration g*u_k, hidden gain g in {1, 2}, abs(u_k) <= U with U in [1/2, 1], mission (x3, v3) = (1, 0), a reading of v1 with error in [-eps, +eps]

- **Section:** §20.16, §20.20
- **Owner gate:** `GATE-SENS-13`
- **Tier / sites:** `G1` · `host`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-190, N20b-13
- **Stated truth:** With p = u0: u1 = 1/g - 2p and u2 = p - 1/g (from v3 = g*(p + u1 + u2) and x3 = g*(2p + u1)); the limits leave 1 - U <= p <= (U + 1/2)/2; the readings [p - eps, p + eps] and [2p - eps, 2p + eps] must be disjoint, eps < p/2; at the largest p the boundary is eps < (U + 1/2)/4, equality excluded (PO-SENS-06)
- **Negative control:** Unguarded single precision misclassifies near the boundary

## Derivation

Zero-order hold over 3 one-second ticks with `x0 = v0 = 0`: `v3 = g*(u0 + u1 + u2) = 0` and `x3 = g*(5/2 u0 + 3/2 u1 + 1/2 u2) = g*(2p + u1) = 1` (using `u2 = -p - u1`), yielding `u1 = 1/g - 2p` and `u2 = p - 1/g`. Input bounds `|u_k| <= U` for both `g in {1, 2}` restrict `1 - U <= p <= (U + 1/2)/2`. Disjoint reading intervals `[p - eps, p + eps]` and `[2p - eps, 2p + eps]` require strict `eps < p/2`, giving supremum `eps < (U + 1/2)/4` (`PO-SENS-06`, `GATE-SENS-13`). Control: unguarded `f32` misclassifies near the strict boundary.

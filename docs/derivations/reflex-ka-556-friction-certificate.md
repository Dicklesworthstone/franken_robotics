+++
rows = ["KA-556"]
tests = ["frob-conformance::cx_reflex::cx_235_cone_infeasibility_certificate"]
pending = "BD-115"
carrier = "BD-115, N22a-08, N22a-09, N22c-02, BD-251"
+++

# Reflex Known Answer `KA-556` (`reflex-ka-556-friction-certificate`)

- **Section:** §22.5, §22.16
- **Owner gate:** GATE-REFLEX-05
- **Tier / sites:** `G1` · host
- **Due:** `M3`
- **Carrying beads:** BD-115, N22a-08, N22a-09, N22c-02, BD-251

## Case and Truth

- **Case:** Friction certificate: 50 N body pushed with 30 N through one contact with mu = 0.5; |f_t| <= mu*f_n, task x = (50, 30) (PO-REFLEX-03)
- **Truth:** y = (0.5, -1) lies on dual cone boundary (0.5 >= 0.5*1) with y^T b = 25 - 30 = -5 N < 0 -> infeasible, class Certified
- **Negative control:** Certificate nudged outside dual cone to y = (0.49, -1) fails exact dual-cone check (BD-115, N22a-08, N22a-09, N22c-02, BD-251)

## Derivation

With $A = I$, $b = (50, 30)^\top$, $\mu = 0.5$, dual vector $y = (1/2, -1)^\top$ satisfies $0.5 \ge 0.5 |-1|$ (on the dual-cone boundary — non-strict check required) and $y^\top b = 25 - 30 = -5 < 0$ (strict), certifying infeasibility (`PO-REFLEX-03`). Nudging to $y = (0.49, -1)$ violates $0.49 \ge 0.50$.

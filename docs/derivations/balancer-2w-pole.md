+++
rows = ["KA-269"]
carrier = "N14b-03, N38b-47, BD-246"
+++

# Skeleton Known Answer `KA-269` (`balancer-2w-pole`)

- **Section:** §14.10
- **Owner gate:** GATE-SKEL-06
- **Tier / sites:** `G1` · referee
- **Due:** `M3`
- **Carrying beads:** N14b-03, N38b-47, BD-246

## Case and Truth

- **Case:** balancer-2w two-wheeled inverted pendulum open-loop unstable pole (m_b=10 kg, l=0.30 m, I_b=0.20, m_w=2 kg, I_w=0.01, r=0.10 m)
- **Truth:** p = sqrt(m_b*g*l / (I_b + m_b*l^2 - (m_b*l)^2/M_e)) = 8.49628 s^-1 (M_e = m_b + m_w + I_w/r^2); free response cosh(p*t) = 2.826 at 0.2 s
- **Negative control:** Gravity reversed (hanging pendulum has no real positive pole) or wheel inertia I_w/r^2 dropped giving 9.1698 s^-1 (N14b-03, N38b-47, BD-246)

## Derivation

Derived by `N38b-47` and tolerance set by `N14b-03` ($10^{-9}$ relative on closed form; 1% on referee free response for $t \le 0.2\,\text{s}$): $M_e = m_b + m_w + I_w/r^2 = 10 + 2 + 0.01/0.01 = 13\,\text{kg}$, $p^2 = m_b g l / (I_b + m_b l^2 - (m_b l)^2 / M_e) = 29.43 / (0.20 + 0.90 - 9/13) = 29.43 / 0.4076923 = 72.18679\,\text{s}^{-2}$, $p = 8.49628\,\text{s}^{-1}$, $\cosh(0.2 p) = 2.826$. Dropping $I_w/r^2$ ($M_e = 12$) gives $p = 9.1698\,\text{s}^{-1}$.

What the control gives (`N38b-30`, due `M3` with `BD-246`): `NC-1901` (owner `N14-KA` first control, gravity reversed) yields $p^2 = -72.18679\,\text{s}^{-2} \le 0$ (no real positive pole); `NC-1902` (second record, wheel inertia $I_w/r^2$ omitted) yields $p = 9.1698\,\text{s}^{-1}$ against $8.49628\,\text{s}^{-1}$ (relative error `7.93%` $\gg 10^{-9}$).

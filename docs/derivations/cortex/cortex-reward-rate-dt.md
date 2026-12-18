+++
rows = ["KA-578"]
carrier = "BD-192, BD-194"
+++

# Cortex Known Answer `KA-578` (`cortex-reward-rate-dt`)

- **Section:** §23.3, §23.21
- **Owner gate:** GATE-CORTEX-06
- **Tier / sites:** `G3` · host, lockstep, referee
- **Due:** `M2`
- **Carrying beads:** BD-192, BD-194

## Case and Truth

- **Case:** Reward rate term over a 10 s episode at 50 Hz and at 100 Hz
- **Truth:** Identical integrated total at both rates (rate * simulated time)
- **Negative control:** A per-step penalty of 1 per control step totals 500 at 50 Hz and 1,000 at 100 Hz (BD-192, BD-194)

## Derivation

Continuous-time reward rate $r$ integrated over $T = 10\,\text{s}$ equals $r \cdot T$ at both 50 Hz ($\Delta t = 0.02\,\text{s}$, 500 steps) and 100 Hz ($\Delta t = 0.01\,\text{s}$, 1,000 steps). DESIGN tolerance proposal: $10^{-12}$ relative in `f64` and $10^{-6}$ relative in `f32` (BD-192, BD-194).

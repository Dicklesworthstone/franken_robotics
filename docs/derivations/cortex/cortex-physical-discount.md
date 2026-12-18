+++
rows = ["KA-579"]
carrier = "N23a-07, BD-197"
+++

# Cortex Known Answer `KA-579` (`cortex-physical-discount`)

- **Section:** §23.3, §23.21
- **Owner gate:** GATE-CORTEX-07
- **Tier / sites:** `G1` · host
- **Due:** `M2`
- **Carrying beads:** N23a-07, BD-197

## Case and Truth

- **Case:** Physical discount gamma(dt) = exp(-beta*dt) with beta = 0.5025 /s at dt = 20 ms and 10 ms
- **Truth:** gamma = 0.9900 at 20 ms and 0.99499 at 10 ms; constant reward rate r is worth 2.000*r at 20 ms and 1.995*r at 10 ms (near r/beta = 1.990*r)
- **Negative control:** One fixed per-step gamma = 0.99 at both rates gives 2.0*r and 1.0*r (N23a-07, BD-197)

## Derivation

With $\beta = 0.5025\,\text{s}^{-1}$: $\exp(-0.5025 \cdot 0.02) = \exp(-0.01005) = 0.990000$, $\exp(-0.5025 \cdot 0.01) = \exp(-0.005025) = 0.994988$; constant rate value $0.02/(1-e^{-0.01005}) = 2.00007\,r$ ($2.000\,r$), $0.01/(1-e^{-0.005025}) = 1.99505\,r$ ($1.995\,r$), limit $1/\beta = 1.99005\,r$ ($1.990\,r$). Also with $\kappa = 2.565\,\text{s}^{-1}$, $\exp(-0.0513) = 0.9500$.

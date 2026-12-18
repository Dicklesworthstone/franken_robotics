+++
rows = ["KA-584"]
carrier = "N23a-10, BD-197"
+++

# Cortex Known Answer `KA-584` (`cortex-critic-gradient-p5`)

- **Section:** §23.6, §23.21
- **Owner gate:** GATE-CORTEX-07
- **Tier / sites:** `G1` · host
- **Due:** `M2`
- **Carrying beads:** N23a-10, BD-197

## Case and Truth

- **Case:** Critic gradient (rule P-5): critic output V = 2, stored value and return R = 0, loss c_V*(V - R)^2
- **Truth:** Gradient into value head 2*c_V*(V - R) = 4*c_V
- **Negative control:** Stored-value form gives gradient 0 instead of 4*c_V (N23a-10, BD-197)

## Derivation

Exact derivative of $L = c_V (V - R)^2$ with respect to critic output $V$ evaluated at $V = 2, R = 0$: $\partial L / \partial V = 2 c_V (V - R) = 4 c_V$.

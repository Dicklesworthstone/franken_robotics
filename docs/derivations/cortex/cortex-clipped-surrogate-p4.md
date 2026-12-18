+++
rows = ["KA-583"]
carrier = "N23a-10, BD-197"
+++

# Cortex Known Answer `KA-583` (`cortex-clipped-surrogate-p4`)

- **Section:** §23.6, §23.21
- **Owner gate:** GATE-CORTEX-07
- **Tier / sites:** `G1` · host
- **Due:** `M2`
- **Carrying beads:** N23a-10, BD-197

## Case and Truth

- **Case:** Clipped surrogate (rule P-4) with eps = 0.2, negative advantage, squared standardized residual 3/2, finite differences in log sigma at ratios 0.5, 1, 2
- **Truth:** 0, -0.5, and -1
- **Negative control:** Reversed clipping branch gives -0.25, -0.5, and 0 (N23a-10, BD-197)

## Derivation

With $\varepsilon = 0.2$, negative advantage $A = -1$, and sample squared standardized residual $3/2$ giving $\partial\rho/\partial\log\sigma = \rho/2$: at $\rho = 0.5 < 1 - \varepsilon$ the clipped branch is flat ($0$); at $\rho = 1$ slope is $-0.5$; at $\rho = 2 > 1 + \varepsilon$ the unclipped side is active with slope $-1$. DESIGN tolerance proposal: $10^{-3}$ relative in `f32`, $10^{-8}$ relative in `f64`.

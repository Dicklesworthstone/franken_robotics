+++
rows = ["KA-582"]
carrier = "N23a-08, BD-197"
+++

# Cortex Known Answer `KA-582` (`cortex-action-law-p3`)

- **Section:** §23.6, §23.21
- **Owner gate:** GATE-CORTEX-07
- **Tier / sites:** `G1` · host
- **Due:** `M2`
- **Carrying beads:** N23a-08, BD-197

## Case and Truth

- **Case:** Action law (rule P-3): unit-variance Gaussians clipped at +1 with means 0 and 1
- **Truth:** Endpoint ratio 0.5/0.158655 = 3.15149 for clipped law (masses 1 - Phi(0) and 1 - Phi(1)); exp(0.5) = 1.64872 for latent law
- **Negative control:** Mixing the clipped and latent action laws is refused with FROB-REF-527 (N23a-08, BD-197)

## Derivation

Standard normal $\Phi(0) = 0.5$, $\Phi(1) = 0.841345$, so $1 - \Phi(1) = 0.158655$. Clipped-Gaussian endpoint mass ratio at $+1$: $0.5 / 0.158655 = 3.15149$. Unclipped latent Gaussian density ratio at $z = 1$: $\exp(0.5) = 1.64872$.

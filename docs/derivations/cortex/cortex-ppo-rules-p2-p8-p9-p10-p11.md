+++
rows = ["KA-586"]
carrier = "N23a-10, N23a-11, N23a-08, N23a-06, BD-197"
+++

# Cortex Known Answer `KA-586` (`cortex-ppo-rules-p2-p8-p9-p10-p11`)

- **Section:** §23.6, §23.21
- **Owner gate:** GATE-CORTEX-07
- **Tier / sites:** `G1` · host, lockstep
- **Due:** `M2`
- **Carrying beads:** N23a-10, N23a-11, N23a-08, N23a-06, BD-197

## Case and Truth

- **Case:** PPO rules P-2, P-8, P-9, P-10, P-11: identical snapshot replay, deadline value with clock, Faulted-world gradient exclusion, normalizer round-trip, clipped-law entropy
- **Truth:** Exact replay (P-2), deadline value = terminal reward (P-8), zero gradient from Faulted world (P-9), exact normalizer round-trip (P-10), clipped entropy matches quadrature and differs from Gaussian (P-11)
- **Negative control:** Three planted defects reproducing reversed branch, stored-value gradient, and packed-sequence read each fail the battery (GATE-CORTEX-07; N23a-06, N23a-08, N23a-10, N23a-11, BD-197)

## Derivation

PPO admission rules: P-2 exact snapshot replay, P-8 deadline value equals terminal reward (DESIGN tolerance proposal: $2\%$ of terminal reward), P-9 zero gradient contribution from `Faulted` worlds, P-10 exact normalizer round-trip, P-11 clipped-law entropy matches quadrature (DESIGN tolerance proposal: $10^{-6}$).

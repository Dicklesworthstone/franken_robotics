+++
rows = ["KA-588"]
carrier = "N23a-19, BD-197"
+++

# Cortex Known Answer `KA-588` (`cortex-shard-statistics`)

- **Section:** §23.9, §23.21
- **Owner gate:** GATE-CORTEX-08
- **Tier / sites:** `G1` · host, cuda
- **Due:** `M2`
- **Carrying beads:** N23a-19, BD-197

## Case and Truth

- **Case:** Shard statistics merge: shards {0, 0} and {4} ((2, 0, 0) and (1, 4, 0))
- **Truth:** Global mean 4/3, variance 32/9 (d = 4, S = 32/3, S/n = 32/9)
- **Negative control:** Per-shard variance is 0 on both shards instead of global 32/9 (N23a-19, BD-197)

## Derivation

Chan parallel merge of $(n_1, \mu_1, M_{2,1}) = (2, 0, 0)$ and $(n_2, \mu_2, M_{2,2}) = (1, 4, 0)$: $n = 3$, $\delta = 4 - 0 = 4$, $\mu = 4/3$, $M_2 = 0 + 0 + 4^2 \cdot 2 \cdot 1 / 3 = 32/3$, variance $M_2 / n = 32/9$. Both shards individually have zero variance.

+++
rows = ["KA-587"]
carrier = "N23a-19, BD-197"
+++

# Cortex Known Answer `KA-587` (`cortex-shard-gradient`)

- **Section:** §23.9, §23.21
- **Owner gate:** GATE-CORTEX-08
- **Tier / sites:** `G1` · host, cuda
- **Due:** `M2`
- **Carrying beads:** N23a-19, BD-197

## Case and Truth

- **Case:** Shard gradient: one valid sample with gradient 1 and three with gradient 0, on one device and across shards of sizes 1 and 3
- **Truth:** 1/4
- **Negative control:** Mean of per-shard means gives 1/2 instead of 1/4 (N23a-19, BD-197)

## Derivation

Exact rational average over global valid count: $(1 + 0 + 0 + 0)/4 = 1/4 = 0.25$. Mean of shard means on shards $\{1\}$ and $\{0, 0, 0\}$ gives $(1 + 0)/2 = 1/2 = 0.5$.

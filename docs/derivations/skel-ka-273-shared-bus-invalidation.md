+++
rows = ["KA-273"]
carrier = "BD-077, N14a-30"
+++

# Skeleton Known Answer `KA-273` (`skel-ka-273-shared-bus-invalidation`)

- **Section:** §14.11
- **Owner gate:** GATE-SKEL-02
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** BD-077, N14a-30

## Case and Truth

- **Case:** Edit of shared electrical bus (global substitution)
- **Truth:** Every electrical and thermal product is invalidated
- **Negative control:** Over-narrow invalidation rule misses downstream electrical or thermal products (BD-077, N14a-30)

## Derivation

Exact specification check for `KA-273` (§14.11, `GATE-SKEL-02`): Every electrical and thermal product is invalidated. Negative control: Over-narrow invalidation rule misses downstream electrical or thermal products (BD-077, N14a-30).

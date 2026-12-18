+++
rows = ["KA-271"]
carrier = "BD-060, BD-077"
+++

# Skeleton Known Answer `KA-271` (`skel-ka-271-two-finger-bus`)

- **Section:** §14.11
- **Owner gate:** GATE-SKEL-04
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** BD-060, BD-077

## Case and Truth

- **Case:** Two fingers on a 1-unit current bus each needing 1 unit at different ticks
- **Truth:** Schedule is feasible; additive peak rule concludes 2 units and falsely excludes it
- **Negative control:** Exclusion from additive peak-only bus contracts fails feasibility verdict (BD-060, BD-077)

## Derivation

Exact specification check for `KA-271` (§14.11, `GATE-SKEL-04`): Schedule is feasible; additive peak rule concludes 2 units and falsely excludes it. Negative control: Exclusion from additive peak-only bus contracts fails feasibility verdict (BD-060, BD-077).

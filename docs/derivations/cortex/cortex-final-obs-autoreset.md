+++
rows = ["KA-577"]
carrier = "BD-192"
+++

# Cortex Known Answer `KA-577` (`cortex-final-obs-autoreset`)

- **Section:** §23.3, §23.21
- **Owner gate:** GATE-CORTEX-06
- **Tier / sites:** `G1` · host, lockstep, referee
- **Due:** `M2`
- **Carrying beads:** BD-192

## Case and Truth

- **Case:** Final observation under explicit reset and under masked automatic reset
- **Truth:** Bitwise identical values in explicit mode obs and masked-autoreset final_obs
- **Negative control:** A mode returning only post-reset observations fails the truncation fixture (BD-192)

## Derivation

Exact bitwise equality: under explicit reset, `obs` holds the terminal state; under masked automatic reset, `final_obs` preserves the identical pre-reset bit pattern.

+++
rows = ["KA-991"]
carrier = "N14b-34, N14b-24"
+++

# Skeleton Known Answer `KA-991` (`skel-ka-991-reduced-humanoid-mass`)

- **Section:** §14.17
- **Owner gate:** GATE-SKEL-11
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** N14b-34, N14b-24

## Case and Truth

- **Case:** Reduced humanoid g1-reduced-30 (31.96314202 kg) vs 38-link source (33.34014202 kg) on 320 N static support at g = 9.81 m/s^2
- **Truth:** Reduced weighs 313.5584 N (<=320 N); source weighs 327.0668 N (>320 N); reduced-model result carries reduction in evidence
- **Negative control:** Importer silently dropping links is refused by mass accounting; reduced profile used as import-parity reference is rejected (N14b-34, N14b-24)

## Derivation

Exact decimal weights at $g = 9.81\,\text{m/s}^2$: $31.96314202 \times 9.81 = 313.5584\,\text{N} \le 320\,\text{N}$ (reduced) vs $33.34014202 \times 9.81 = 327.0668\,\text{N} > 320\,\text{N}$ (source). Reported masses stay `to-set` until re-read from primary source.

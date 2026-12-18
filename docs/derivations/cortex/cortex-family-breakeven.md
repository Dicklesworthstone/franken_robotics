+++
rows = ["KA-589"]
carrier = "N23b-24, BD-321"
+++

# Cortex Known Answer `KA-589` (`cortex-family-breakeven`)

- **Section:** §23.11, §23.21
- **Owner gate:** (none — sizing arithmetic)
- **Tier / sites:** `G1` · host
- **Due:** `M4`
- **Carrying beads:** N23b-24, BD-321

## Case and Truth

- **Case:** Family break-even N > P/(s*(1 - f)) at P = 60 GPU-hours, f = 0.1, s = 410 s (quadruped) and s = 0.5..1 GPU-hour (humanoid)
- **Truth:** 216,000/(410*0.9) = 585.4 (~590 quadruped designs); 66.7 to 133.3 (~70 to 130 humanoid designs); training-phase speedup ceiling 1/f = 10
- **Negative control:** none stated

## Derivation

Break-even arithmetic (inputs FACT to re-read at M4; control stays `none stated` until BD-321/N38b-33): $P = 60\,\text{GPU-h} = 216{,}000\,\text{s}$, $f = 0.1$, $s = 410\,\text{s} \implies 216{,}000 / (410 \times 0.9) = 216{,}000/369 = 585.366 \approx 585.4$ (~590 quadrupeds); for $s \in [0.5, 1]\,\text{GPU-h}$, $60 / (0.9 s) \in [66.7, 133.3]$ (~70 to 130 humanoids); speedup ceiling $1/f = 10$.

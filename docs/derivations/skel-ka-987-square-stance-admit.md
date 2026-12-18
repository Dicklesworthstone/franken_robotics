+++
rows = ["KA-987"]
carrier = "N14b-29, N14b-32"
+++

# Skeleton Known Answer `KA-987` (`skel-ka-987-square-stance-admit`)

- **Section:** §14.16
- **Owner gate:** GATE-SKEL-10
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** N14b-29, N14b-32

## Case and Truth

- **Case:** Four identical 1-joint legs (0.25 m, 10 N*m -> 40 N/foot), 16 kg body (156.96 N at 9.81 m/s^2), square stance (+-0.2, +-0.2) m, CoM centred
- **Truth:** 981/25
- **Negative control:** Capability table with one outer row tightened by 5% violates inner <= outer inclusion (N14b-29, N14b-32, N14b-27)

## Derivation

Exact rational: $W = 16 \times 9.81 = 3924/25 = 156.96\,\text{N}$; per foot $W/4 = 981/25 = 39.24\,\text{N} \le 40\,\text{N}$ (admitted).

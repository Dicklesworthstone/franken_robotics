+++
rows = ["KA-266"]
carrier = "N14b-03, BD-246, BD-106"
+++

# Skeleton Known Answer `KA-266` (`skel-ka-266-ackermann-closure`)

- **Section:** §14.10
- **Owner gate:** GATE-SKEL-06
- **Tier / sites:** `G1` · host
- **Due:** `M3`
- **Carrying beads:** N14b-03, BD-246, BD-106

## Case and Truth

- **Case:** Ackermann base with wheelbase L and steer angle delta
- **Truth:** Turning radius L/tan(delta); growth vector (2, 3, 4)
- **Negative control:** Steering linkage with tie rod on wrong arm breaks cot(delta_o) - cot(delta_i) = w/L (N14b-03, BD-246, BD-106)

## Derivation

Exact specification check for `KA-266` (§14.10, `GATE-SKEL-06`): Turning radius L/tan(delta); growth vector (2, 3, 4). Negative control: Steering linkage with tie rod on wrong arm breaks cot(delta_o) - cot(delta_i) = w/L (N14b-03, BD-246, BD-106).

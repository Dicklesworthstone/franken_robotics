+++
rows = ["KA-276"]
carrier = "N14a-11"
+++

# Skeleton Known Answer `KA-276` (`skel-ka-276-lidar-symmetry-breaker`)

- **Section:** §14.13
- **Owner gate:** GATE-SKEL-04
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** N14a-11

## Case and Truth

- **Case:** Forward lidar mounted on quad-mammal with assert_obs: C2xC2
- **Truth:** Refused (FROB-REF-109) naming the forward lidar mount as symmetry breaker
- **Negative control:** Trusted symmetry declaration skipping observation-group computation fails to raise FROB-REF-109 (N14a-11)

## Derivation

Exact specification check for `KA-276` (§14.13, `GATE-SKEL-04`): Refused (FROB-REF-109) naming the forward lidar mount as symmetry breaker. Negative control: Trusted symmetry declaration skipping observation-group computation fails to raise FROB-REF-109 (N14a-11).

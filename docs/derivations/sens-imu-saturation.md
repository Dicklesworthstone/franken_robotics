+++
[[row]]
id = "KA-513"
carrier = "N20a-14"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::imu_saturation_flag"]
+++

# KA-513: IMU saturation: a drop test that exceeds the card range

- **Section:** §20.8
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-14
- **Stated truth:** The reading clips at the card range and carries the flag saturated
- **Negative control:** (set: N20a-14) a model that passes the true value through (plan-time: none stated)

## Derivation

An acceleration exceeding full-scale range clips to `+-range_max` and raises the `saturated` flag (`GATE-SENS-14`). Control (set: `N20a-14`): passing the unclipped value through without setting `saturated`.

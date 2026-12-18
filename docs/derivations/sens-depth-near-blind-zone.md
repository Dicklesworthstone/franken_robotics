+++
[[row]]
id = "KA-519"
carrier = "N20a-20"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::depth_near_blind_zone"]
+++

# KA-519: Depth near-plane blind zone: a plane swept through the near limit

- **Section:** §20.8
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-20
- **Stated truth:** Samples inside the blind zone are masked by the range mask
- **Negative control:** (set: N20a-20) a model that reports the true distance inside the blind zone; second, the non-strict comparison d <= range_min (plan-time: none stated)

## Derivation

Samples with `d < range_min` are masked with the range mask; `d == range_min` is valid (`GATE-SENS-14`). Control (set: `N20a-20`): reporting true distance inside the blind zone, or using non-strict `d <= range_min`.

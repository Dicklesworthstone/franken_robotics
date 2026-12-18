+++
[[row]]
id = "KA-510"
carrier = "N20a-13"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::encoder_wraparound_counts"]
+++

# KA-510: Joint encoder over a prescribed rotation

- **Section:** §20.5, §20.8
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-13
- **Stated truth:** The tick count equals the count implied by the card's resolution, with index offset and wraparound
- **Negative control:** (set: N20a-13) the unwrapped count reported by a single-turn device, 10,340 against 2,148 (plan-time: none stated)

## Derivation

With 12-bit single-turn resolution (`4096` counts/rev), index offset `100`, and `2.5` revolutions (`2.5 * 4096 = 10240` ticks): unwrapped count is `100 + 10240 = 10340`; wrapped single-turn reading is `10340 mod 4096 = 2148` (`GATE-SENS-14`). Control (set: `N20a-13`): reporting unwrapped `10340` instead of wrapped `2148`.

+++
[[row]]
id = "KA-511"
carrier = "N20a-13"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::encoder_backlash_deadzone"]
+++

# KA-511: Encoder behind a transmission with backlash: reversal test

- **Section:** §20.8
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-13
- **Stated truth:** Load-side motion inside the dead zone of the transmission card is hidden
- **Negative control:** (set: N20a-13) an encoder that reads the load angle regardless of side, 5 counts for the push (plan-time: none stated)

## Derivation

With motor-side encoder (`side = motor`) behind a 32-count backlash dead zone, a 5-count load-side push inside the dead zone produces 0 motor-side counts. Tolerance (set: `N20a-13`): exact in counts (`GATE-SENS-14`). Control (set: `N20a-13`): reading the load angle regardless of `side` reports 5 counts.

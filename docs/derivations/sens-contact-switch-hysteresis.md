+++
[[row]]
id = "KA-515"
carrier = "N20a-15"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::contact_switch_hysteresis"]
+++

# KA-515: Contact switch under a slow load ramp

- **Section:** §20.8
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-15
- **Stated truth:** Switches at the threshold pair, with hysteresis
- **Negative control:** (set: N20a-15) the single-threshold mutant at 8 N, which chatters (plan-time: none stated)

## Derivation

Schmitt-trigger hysteresis threshold pair `(F_high, F_low)` prevents chatter under noisy slow ramps around `8 N`. Tolerance (set: `N20a-15`): exact in sample index (`GATE-SENS-14`). Control (set: `N20a-15`): single-threshold mutant at `8 N` chatters.

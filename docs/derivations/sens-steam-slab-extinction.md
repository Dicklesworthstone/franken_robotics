+++
[[row]]
id = "KA-484"
carrier = "N20a-22"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::steam_slab_two_way_extinction"]
+++

# KA-484: Steam slab in front of an active sensor

- **Section:** §20.6, §20.20
- **Owner gate:** `GATE-SENS-07`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-22
- **Stated truth:** Power fraction exp(-2*sigma*l); with sigma = 2 m^-1 and a 5% threshold every return is lost behind more than ln(20)/4 = 0.75 m
- **Negative control:** One-way attenuation exp(-sigma*l) for an active sensor

## Derivation

Two-way active-sensor attenuation is `exp(-2 * sigma * l)`. Setting `exp(-2 * 2 * l) = 0.05 = 1/20` yields `l = ln(20) / 4 = 2.99573227 / 4 = 0.748933... m` (printed `0.75 m`; at `l = 0.70 m`, `exp(-2.8) = 0.060810 > 0.05`). Tolerance (set: `N20a-22`): the transition lies between `L = 0.74 m` and `L = 0.76 m` (`+-0.01 m` around `0.75 m`, `GATE-SENS-07`). Control: one-way `exp(-sigma*l)` doubles the cutoff to `ln(20)/2 = 1.498 m`.

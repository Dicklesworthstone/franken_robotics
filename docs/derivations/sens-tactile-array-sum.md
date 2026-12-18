+++
[[row]]
id = "KA-523"
carrier = "N20a-19"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::tactile_array_resultant"]
+++

# KA-523: Tactile array [F]

- **Section:** §20.5
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-19
- **Stated truth:** The resultant load equals the sum over taxels
- **Negative control:** (set: N20a-19) the total in every taxel (the registered control); point sampling (N20a-18) (plan-time: none stated)

## Derivation

Normal load integrated over all non-saturated taxel footprints equals the total contact load (`GATE-SENS-14`). Tolerance (set: `N20a-19`, shared with `N38a-31`): `10^-12` relative in `f64`, `10^-4` in `f32`. Control (set: `N20a-19`): reporting the full total in every taxel (or point sampling, `N20a-18`).

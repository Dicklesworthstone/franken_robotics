+++
[[row]]
id = "KA-492"
carrier = "N20a-42, BD-240"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::planted_alias_suite_64"]
+++

# KA-492: Planted alias suite of 64 layouts

- **Section:** §20.12, §20.21
- **Owner gate:** `GATE-SENS-09`
- **Tier / sites:** `G1` · `referee`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-42, BD-240
- **Stated truth:** Every planted alias is found and no witness is reported on the rest; the T-junction and late-packet docking witnesses pass the checker
- **Negative control:** (set: N20a-42) a search that reports the nearest pair regardless of distance, which yields witnesses on clean layouts (plan-time: none stated)

## Derivation

On the 64-layout planted alias suite, recall is 100% on planted aliases and false-witness count is 0 (`GATE-SENS-09`; one false witness trips `KILL-ALIAS`). Control (set: `N20a-42`): nearest-pair search without threshold produces false witnesses on clean layouts.

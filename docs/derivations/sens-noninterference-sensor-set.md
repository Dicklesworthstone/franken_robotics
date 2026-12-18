+++
[[row]]
id = "KA-507"
carrier = "BD-215, N20a-04"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::noninterference_sensor_set"]
+++

# KA-507: Noninterference, sensor set: add, remove or reorder sensors that no controller consumes

- **Section:** §20.17, §20.20
- **Owner gate:** `GATE-SENS-03`
- **Tier / sites:** `G3` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-215, N20a-04
- **Stated truth:** The outputs of every other sensor, and physics, unchanged (INV-SENS-06)
- **Negative control:** A sensor added to a draw-order generator

## Derivation

Because every sensor's noise stream is keyed by sensor identity rather than draw order (`INV-SENS-06`), adding, removing, or reordering unconsumed sensors preserves all other sensor outputs and physics digests (`GATE-SENS-03`). Control: using a shared sequential draw-order RNG shifts sibling sensor outputs.

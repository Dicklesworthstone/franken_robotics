+++
[[row]]
id = "KA-505"
carrier = "BD-215, N20a-33"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::noninterference_presentation"]
+++

# KA-505: Noninterference, presentation: turn the viewer, stills or the telemetry level on or off

- **Section:** §20.17, §20.20
- **Owner gate:** `GATE-SENS-03`
- **Tier / sites:** `G3` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-215, N20a-33
- **Stated truth:** Every physics digest and every delivered observation unchanged (INV-SENS-01)
- **Negative control:** (set: N20a-33) a still renderer that advances a noise counter, which changes the digests (plan-time: none stated for this property)

## Derivation

Toggling viewer, stills, or telemetry level leaves every physics digest and delivered observation byte-identical (`INV-SENS-01`, `GATE-SENS-03`). Control (set: `N20a-33`): a still renderer that advances a shared noise counter mutates digests.

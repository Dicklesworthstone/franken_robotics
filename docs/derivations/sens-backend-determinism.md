+++
[[row]]
id = "KA-524"
carrier = "BD-187"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::backend_determinism_digests"]
+++

# KA-524: Sensor outputs across backends

- **Section:** §20.21
- **Owner gate:** `GATE-SENS-02`
- **Tier / sites:** `G5` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-187
- **Stated truth:** Sensor outputs, masks and delivered-observation digests agree across backends inside their determinism class
- **Negative control:** none stated

## Derivation

Cross-backend digests of sensor outputs, masks, and delivered observations agree within the declared determinism class (`GATE-SENS-02`). Control remains `none stated` (open obligation for `N38b-32`).

+++
[[row]]
id = "KA-506"
carrier = "BD-215"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::noninterference_hidden_truth"]
+++

# KA-506: Noninterference, truth: change simulator truth behind a sensor that is disconnected, masked or not yet delivered

- **Section:** §20.17, §20.20
- **Owner gate:** `GATE-SENS-03`
- **Tier / sites:** `G3` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-215
- **Stated truth:** The actor's inputs and commands unchanged
- **Negative control:** none stated for this property (the planted leaks of KA-497 apply)

## Derivation

Perturbing simulator truth behind a disconnected, masked, or undelivered sensor leaves actor inputs and commands unchanged (`GATE-SENS-03`). Control remains `none stated` (open obligation for `N38b-32`).

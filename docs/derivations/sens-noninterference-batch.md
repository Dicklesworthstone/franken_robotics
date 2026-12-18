+++
[[row]]
id = "KA-508"
carrier = "BD-215"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::noninterference_batch_8192"]
+++

# KA-508: Noninterference, batch: the same world address alone, in a batch of 8,192, and beside worlds with different sensor suites

- **Section:** §20.17, §20.20
- **Owner gate:** `GATE-SENS-03`
- **Tier / sites:** `G5` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-215
- **Stated truth:** That world's delivered observations unchanged (INV-SENS-09)
- **Negative control:** none stated for this property

## Derivation

World-scoped keyed state and per-world buffers ensure identical delivered observations whether run alone, in a batch of 8,192, or beside heterogeneous suites (`INV-SENS-09`, `GATE-SENS-03`). Control remains `none stated` (open obligation for `N38b-32`).

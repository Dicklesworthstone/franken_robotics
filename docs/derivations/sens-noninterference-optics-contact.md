+++
[[row]]
id = "KA-509"
carrier = "BD-215"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::noninterference_optics_contact"]
+++

# KA-509: Noninterference, optics against contact: change an optical card, or an interface card

- **Section:** §20.17, §20.20
- **Owner gate:** `GATE-SENS-03`
- **Tier / sites:** `G3` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-215
- **Stated truth:** Physics digests, or ray outputs, respectively unchanged
- **Negative control:** none stated for this property (the scene chapter's control: a build that derives friction from r0)

## Derivation

Optical cards and contact-interface cards are strictly decoupled domains (`GATE-SENS-03`). Control remains `none stated` (open obligation for `N38b-32`).
